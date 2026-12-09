//! Shared contracts for the US federal statistics connectors (SPEC-0034 §4.1–§4.5).

pub mod attribution;
pub mod capture;
pub mod fold;
pub mod ids;
pub mod meta;
pub mod period;
pub mod release;
pub mod value;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use jiff::civil::{date, time};
    use jiff::{SignedDuration, Timestamp};
    use rand::rngs::SmallRng;
    use rand::{RngExt, SeedableRng};
    use sentinel_core::{ProviderId, SeriesId};

    use super::attribution::{is_late, EvidenceCtx, KnownAtEvidence, RevisionClass};
    use super::capture::{UsCapture, UsRow};
    use super::fold::{evidence_of, fold_us_capture, observations_from_deltas};
    use super::ids::{format_series_id, normalize_us_code, parse_series_id, slug, US_PREFIXES};
    use super::meta::UsDiagnostics;
    use super::period::iso_week_monday;
    use super::release::{
        collect_releases, local_release, select_release_events, CalendarCandidate,
        CandidateReleases, NoReleases, ReleaseEvent, ReleaseProgramId, ReleaseSource,
        ScheduleInstant, StaticReleases, ALL_PROGRAMS, BEA_ANY, BLS_ANY, BLS_CPI, CFTC_COT,
        EIA_WPSR, FISCAL_MTS,
    };
    use crate::error::ProviderError;
    use crate::vintage::{apply_deltas, open_segments, KnownAtBasis, SegmentDelta, VintageSegment};

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn sid(s: &str) -> SeriesId {
        SeriesId::new(s).unwrap()
    }

    fn pid(s: &str) -> ProviderId {
        ProviderId::new(s).unwrap()
    }

    #[test]
    fn ids_round_trip() {
        let samples = [
            "bls:CUUR0000SA0",
            "bls:CUUR0000SA0/AAVG",
            "bea:NIPA/T10101/A191RL/Q",
            "bea:NIUnderlyingDetail/U20405/DPCERG/M",
            "eia:PET.WCESTUS1.W",
            "eia:ELEC.SALES.CO-RES.A",
            "fiscal:dts/tga_close",
            "fiscal:air/marketable/treasury_bills",
            "fiscal:mts1/deficit",
            "cftc:legacy/fo/102741/noncomm_net",
            "cftc:tff/fc/13874A/lev_money_net_pct_oi",
            "cftc:tff/fo/13874+/lev_money_net",
        ];
        for raw in samples {
            let id = sid(raw);
            let parsed = parse_series_id(&id).unwrap_or_else(|e| panic!("failed {raw}: {e}"));
            let formatted = format_series_id(&parsed).unwrap();
            assert_eq!(formatted.as_str(), raw);
            assert_eq!(parse_series_id(&formatted).unwrap(), parsed);
        }
    }

    #[test]
    fn macro_us_ids_fit() {
        let longest_samples = [
            format!("bls:{}/AAVG", "A".repeat(40)),
            format!("bea:NIUnderlyingDetail/T12345678/{}/Q", "A".repeat(16)),
            format!("eia:{}.W", "A".repeat(99)),
            "fiscal:air/interest_bearing_debt/total_interest_bearing_debt".to_owned(),
            "cftc:disagg/fc/13874+/other_rept_net_pct_oi".to_owned(),
        ];
        for s in longest_samples {
            assert!(s.len() <= 128, "len {} > 128 for {s}", s.len());
            let id = sid(&s);
            let parsed = parse_series_id(&id).unwrap();
            assert_eq!(format_series_id(&parsed).unwrap().as_str(), s);
        }
    }

    #[test]
    fn ids_rejected_without_transport() {
        let invalid = [
            "bls:cuur0000sa0",
            "bls.CUUR0000SA0",
            "bea:NIPA/T10101/A191RL/X",
            "eia:EBA.CISO-ALL.D.H",
            "fiscal:dtp/unknown",
            "cftc:legacy/fo/10274'/oi",
            "cftc:legacy/fo/1387+4/oi",
            "cftc:legacy/fo/13874++/oi",
            "cftc:legacy/fo/102741/comm_spread",
        ];
        for raw in invalid {
            let id = sid(raw);
            let err = parse_series_id(&id).unwrap_err();
            assert!(
                matches!(err, ProviderError::Unsupported(_)),
                "{raw} expected Unsupported, got {err:?}"
            );
        }
        let long_code = "A".repeat(129);
        assert!(matches!(
            normalize_us_code("BLS", &long_code),
            Err(ProviderError::Unsupported(_))
        ));
        assert!(SeriesId::new(format!("bls:{long_code}")).is_err());
    }

    #[test]
    fn prefix_handlers_normalize() {
        assert_eq!(
            normalize_us_code("BLS", "CUUR0000SA0").unwrap(),
            "CUUR0000SA0"
        );
        assert_eq!(
            normalize_us_code("BEA", "niunderlyingdetail/U20405/DPCERG/M").unwrap(),
            "NIUnderlyingDetail/U20405/DPCERG/M"
        );
        assert_eq!(
            normalize_us_code("EIA", "pet.rwtc.d").unwrap(),
            "PET.RWTC.D"
        );
        assert_eq!(
            normalize_us_code("CFTC", "tff/fo/13874+/lev_money_net").unwrap(),
            "tff/fo/13874+/lev_money_net"
        );
        assert!(matches!(
            normalize_us_code("CFTC", "legacy/fo/102741/{x}"),
            Err(ProviderError::Unsupported(_))
        ));
        let fiscal = US_PREFIXES.iter().find(|p| p.prefix == "FISCAL").unwrap();
        assert_eq!(
            (fiscal.namespace, fiscal.provider_id),
            ("fiscal", "fiscal_data")
        );
        let cftc = US_PREFIXES.iter().find(|p| p.prefix == "CFTC").unwrap();
        assert_eq!((cftc.namespace, cftc.provider_id), ("cftc", "cftc_cot"));
    }

    #[test]
    fn release_select_latest_version_only() {
        let cands = vec![
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-02T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-13T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-01-14T00:00:00Z")],
                reference: None,
                label: Some("v1".into()),
            },
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-12T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-15T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-01-16T00:00:00Z")],
                reference: None,
                label: Some("v2".into()),
            },
        ];
        let from = ts("2026-01-01T00:00:00Z");
        let to = ts("2026-01-31T00:00:00Z");

        let s1 = select_release_events(&cands, BLS_CPI, from, to, ts("2026-01-16T12:00:00Z"));
        assert_eq!(s1.row_errors, 0);
        assert_eq!(s1.events.len(), 1);
        assert_eq!(s1.events[0].released_at, ts("2026-01-15T13:30:00Z"));

        let s2 = select_release_events(&cands, BLS_CPI, from, to, ts("2026-01-14T12:00:00Z"));
        assert_eq!(s2.row_errors, 0);
        assert!(s2.events.is_empty());

        let s3 = select_release_events(&cands, BLS_CPI, from, to, ts("2026-01-11T00:00:00Z"));
        assert_eq!(s3.row_errors, 0);
        assert!(s3.events.is_empty());

        for check_as_of in [
            "2026-01-01T00:00:00Z",
            "2026-01-11T00:00:00Z",
            "2026-01-13T14:00:00Z",
            "2026-01-14T12:00:00Z",
            "2026-01-16T12:00:00Z",
        ] {
            let sel = select_release_events(&cands, BLS_CPI, from, to, ts(check_as_of));
            assert!(
                sel.events
                    .iter()
                    .all(|e| e.released_at != ts("2026-01-13T13:30:00Z")),
                "superseded instant leaked at {check_as_of}"
            );
        }
    }

    #[test]
    fn release_select_terminal_dropped() {
        let cands = vec![
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-02T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-13T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-01-14T00:00:00Z")],
                reference: None,
                label: None,
            },
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-10T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-13T13:30:00Z")),
                terminal: true,
                confirmed_at: vec![ts("2026-01-14T00:00:00Z")],
                reference: None,
                label: None,
            },
        ];
        let sel = select_release_events(
            &cands,
            BLS_CPI,
            ts("2026-01-01T00:00:00Z"),
            ts("2026-01-31T00:00:00Z"),
            ts("2026-01-20T00:00:00Z"),
        );
        assert_eq!(sel.row_errors, 0);
        assert!(sel.events.is_empty());
        assert!(sel.pending.is_empty());
    }

    #[test]
    fn release_select_requires_confirmation() {
        let t = ts("2026-01-13T13:30:00Z");
        let t_minus_1s = t.checked_sub(SignedDuration::from_secs(1)).unwrap();
        let t_plus_30m = t.checked_add(SignedDuration::from_mins(30)).unwrap();
        let t_plus_1h = t.checked_add(SignedDuration::from_hours(1)).unwrap();
        let from = ts("2026-01-01T00:00:00Z");

        let unconfirmed = vec![CalendarCandidate {
            program: BLS_CPI,
            event_key: "k1".into(),
            version_known_at: ts("2026-01-02T00:00:00Z"),
            schedule: ScheduleInstant::Utc(t),
            terminal: false,
            confirmed_at: vec![t_minus_1s],
            reference: None,
            label: None,
        }];

        // For as_of < T (and to = as_of): no event, pending empty.
        let before = select_release_events(&unconfirmed, BLS_CPI, from, t_minus_1s, t_minus_1s);
        assert!(before.events.is_empty());
        assert!(before.pending.is_empty());

        // For as_of >= T: no event, pending == [T].
        for cutoff in [t, t_plus_30m, t_plus_1h] {
            let sel = select_release_events(&unconfirmed, BLS_CPI, from, cutoff, cutoff);
            assert!(sel.events.is_empty());
            assert_eq!(sel.pending, vec![t]);
        }

        // Now with confirmation at T + 1h.
        let confirmed = vec![CalendarCandidate {
            confirmed_at: vec![t_minus_1s, t_plus_1h],
            ..unconfirmed[0].clone()
        }];
        let at_30m = select_release_events(&confirmed, BLS_CPI, from, t_plus_30m, t_plus_30m);
        assert!(at_30m.events.is_empty());
        assert_eq!(at_30m.pending, vec![t]);

        let at_1h = select_release_events(&confirmed, BLS_CPI, from, t_plus_1h, t_plus_1h);
        assert_eq!(at_1h.events.len(), 1);
        assert_eq!(at_1h.events[0].released_at, t);
        assert!(at_1h.pending.is_empty());

        // Terminal latest version appears in neither list.
        let term = vec![CalendarCandidate {
            terminal: true,
            ..confirmed[0].clone()
        }];
        let term_sel = select_release_events(&term, BLS_CPI, from, t_plus_1h, t_plus_1h);
        assert!(term_sel.events.is_empty());
        assert!(term_sel.pending.is_empty());
    }

    #[test]
    fn release_select_instants() {
        let from = ts("2026-01-01T00:00:00Z");
        let to = ts("2026-12-31T00:00:00Z");
        let as_of = ts("2026-12-31T00:00:00Z");

        let make = |key: &str, schedule: ScheduleInstant| CalendarCandidate {
            program: BLS_CPI,
            event_key: key.into(),
            version_known_at: from,
            schedule,
            terminal: false,
            confirmed_at: vec![as_of],
            reference: None,
            label: None,
        };

        let cands = vec![
            make(
                "d1",
                ScheduleInstant::DateOnly {
                    date: date(2026, 2, 10),
                    tz: "America/New_York".into(),
                },
            ),
            make(
                "d2",
                ScheduleInstant::DateOnly {
                    date: date(2026, 3, 7),
                    tz: "America/New_York".into(),
                },
            ),
            make(
                "z1",
                ScheduleInstant::Zoned {
                    local: date(2026, 11, 1).at(1, 30, 0, 0),
                    tz: "America/New_York".into(),
                },
            ),
            make(
                "z2",
                ScheduleInstant::Zoned {
                    local: date(2026, 3, 8).at(2, 30, 0, 0),
                    tz: "America/New_York".into(),
                },
            ),
        ];
        let sel = select_release_events(&cands, BLS_CPI, from, to, as_of);
        assert_eq!(sel.row_errors, 0);
        let times: Vec<Timestamp> = sel.events.iter().map(|e| e.released_at).collect();
        assert_eq!(
            times,
            vec![
                ts("2026-02-11T05:00:00Z"),
                ts("2026-03-08T05:00:00Z"),
                ts("2026-03-08T07:30:00Z"),
                ts("2026-11-01T06:30:00Z"),
            ]
        );

        let bad_tz = vec![make(
            "mars",
            ScheduleInstant::DateOnly {
                date: date(2026, 2, 10),
                tz: "Mars/Base".into(),
            },
        )];
        let sel_bad = select_release_events(&bad_tz, BLS_CPI, from, to, as_of);
        assert!(sel_bad.events.is_empty());
        assert!(sel_bad.pending.is_empty());
        assert_eq!(sel_bad.row_errors, 1);

        let unmap = vec![make("u", ScheduleInstant::Unmappable)];
        let sel_unmap = select_release_events(&unmap, BLS_CPI, from, to, as_of);
        assert!(sel_unmap.events.is_empty());
        assert!(sel_unmap.pending.is_empty());
        assert_eq!(sel_unmap.row_errors, 1);

        // Host-level fold over CandidateReleases with Mars/Base + valid confirmed event within 72h -> Capture fallback.
        let c = ts("2026-02-12T15:00:00Z");
        let valid_ev = CalendarCandidate {
            program: BLS_CPI,
            event_key: "valid".into(),
            version_known_at: from,
            schedule: ScheduleInstant::Utc(ts("2026-02-12T13:30:00Z")),
            terminal: false,
            confirmed_at: vec![ts("2026-02-12T14:00:00Z")],
            reference: None,
            label: None,
        };
        let src = CandidateReleases(vec![bad_tz[0].clone(), valid_ev]);
        let mut diag = UsDiagnostics::default();
        let collected = collect_releases(
            &src,
            "bls",
            RevisionClass::Revisable,
            &[BLS_CPI],
            c,
            None,
            &mut diag,
        );
        assert_eq!(diag.release_row_errors, 1);
        assert!(collected.events.is_empty());

        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &collected.events,
            pending: &collected.pending,
            max_gap: collected.max_gap,
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2026, 1, 1),
                period_label: "2026|M01".into(),
                value: Some(315.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 1);
        assert_eq!(evidence_of(&deltas[0]), Some(KnownAtEvidence::Capture));
        assert_eq!(diag.release_row_errors, 1);
    }

    #[test]
    fn release_select_window_and_order() {
        let as_of = ts("2026-06-01T00:00:00Z");
        let mk = |k: &str, t: &str| CalendarCandidate {
            program: BLS_CPI,
            event_key: k.into(),
            version_known_at: ts("2026-01-01T00:00:00Z"),
            schedule: ScheduleInstant::Utc(ts(t)),
            terminal: false,
            confirmed_at: vec![as_of],
            reference: None,
            label: Some(k.into()),
        };
        let cands = vec![
            mk("e5", "2026-05-15T13:30:00Z"),
            mk("e1", "2026-01-15T13:30:00Z"),
            mk("e3_b", "2026-03-15T13:30:00Z"),
            mk("e3_a", "2026-03-15T13:30:00Z"),
            mk("e2", "2026-02-15T13:30:00Z"),
        ];
        let sel = select_release_events(
            &cands,
            BLS_CPI,
            ts("2026-02-15T13:30:00Z"),
            ts("2026-03-15T13:30:00Z"),
            as_of,
        );
        let labels: Vec<&str> = sel
            .events
            .iter()
            .map(|e| e.label.as_deref().unwrap())
            .collect();
        assert_eq!(labels, vec!["e2", "e3_a", "e3_b"]);
    }

    #[test]
    fn local_release_vectors() {
        assert_eq!(
            local_release(date(2025, 1, 10), time(8, 30, 0, 0), "America/New_York").unwrap(),
            ts("2025-01-10T13:30:00Z")
        );
        assert_eq!(
            local_release(date(2026, 6, 12), time(15, 30, 0, 0), "America/New_York").unwrap(),
            ts("2026-06-12T19:30:00Z")
        );
        assert_eq!(
            local_release(date(2026, 11, 1), time(1, 30, 0, 0), "America/New_York").unwrap(),
            ts("2026-11-01T06:30:00Z")
        );
        assert_eq!(
            local_release(date(2026, 3, 8), time(2, 30, 0, 0), "America/New_York").unwrap(),
            ts("2026-03-08T07:30:00Z")
        );
    }

    #[test]
    fn rule_l_superseded_schedule_not_used() {
        let src = CandidateReleases(vec![
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-02T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-13T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-01-14T00:00:00Z")],
                reference: None,
                label: None,
            },
            CalendarCandidate {
                program: BLS_CPI,
                event_key: "k1".into(),
                version_known_at: ts("2026-01-12T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-01-15T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-01-16T00:00:00Z")],
                reference: None,
                label: None,
            },
        ]);
        let prior = VintageSegment {
            series_id: "bls:CUUR0000SA0".into(),
            observation_date: date(2025, 12, 1),
            value: 300.0,
            is_preliminary: false,
            known_at: ts("2026-01-10T00:00:00Z"),
            known_at_basis: KnownAtBasis::Fetch,
            first_seen: ts("2026-01-10T00:00:00Z"),
            last_seen: ts("2026-01-10T00:00:00Z"),
            realtime_end: None,
            vintage_id: "bls.c-20260110T000000Z-0000".into(),
        };

        // Capture 1: C = 2026-01-14T10:00:00Z -> Capture (not 2026-01-13T13:30:00Z).
        let c1 = ts("2026-01-14T10:00:00Z");
        let mut d1 = UsDiagnostics::default();
        let col1 = collect_releases(
            &src,
            "bls",
            RevisionClass::Revisable,
            &[BLS_CPI],
            c1,
            None,
            &mut d1,
        );
        let ctx1 = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &col1.events,
            pending: &col1.pending,
            max_gap: col1.max_gap,
        };
        let cap1 = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c1,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(301.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let deltas1 = fold_us_capture(std::slice::from_ref(&prior), &cap1, &ctx1, &mut d1).unwrap();
        assert_eq!(deltas1.len(), 2);
        let SegmentDelta::New(seg1) = &deltas1[1] else {
            panic!("expected New");
        };
        assert_eq!(seg1.known_at, c1);
        assert_eq!(evidence_of(&deltas1[1]), Some(KnownAtEvidence::Capture));

        // Capture 2: separate run from same prior at C = 2026-01-16T12:00:00Z -> CalendarLatest 2026-01-15T13:30:00Z.
        let c2 = ts("2026-01-16T12:00:00Z");
        let mut d2 = UsDiagnostics::default();
        let col2 = collect_releases(
            &src,
            "bls",
            RevisionClass::Revisable,
            &[BLS_CPI],
            c2,
            None,
            &mut d2,
        );
        let ctx2 = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &col2.events,
            pending: &col2.pending,
            max_gap: col2.max_gap,
        };
        let cap2 = UsCapture {
            captured_at: c2,
            ..cap1
        };
        let deltas2 = fold_us_capture(&[prior], &cap2, &ctx2, &mut d2).unwrap();
        assert_eq!(deltas2.len(), 2);
        let SegmentDelta::New(seg2) = &deltas2[1] else {
            panic!("expected New");
        };
        assert_eq!(seg2.known_at, ts("2026-01-15T13:30:00Z"));
        assert_eq!(
            evidence_of(&deltas2[1]),
            Some(KnownAtEvidence::CalendarLatest)
        );
    }

    #[test]
    fn rule_l_first_print() {
        let rel = ts("2026-01-13T13:30:00Z");
        let c = ts("2026-01-13T13:45:00Z");
        let events = vec![ReleaseEvent {
            program: BLS_CPI,
            released_at: rel,
            reference: None,
            label: None,
        }];
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(310.5),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 1);
        assert_eq!(
            evidence_of(&deltas[0]),
            Some(KnownAtEvidence::CalendarLatest)
        );
        let SegmentDelta::New(seg) = &deltas[0] else {
            panic!("expected New");
        };
        assert_eq!(seg.known_at, rel);
        assert!(seg.vintage_id.starts_with("bls.l-20260113T133000Z-"));
        assert_eq!(seg.vintage_id.len(), 87);
    }

    #[test]
    fn rule_l_gap_exceeded_falls_back() {
        let rel = ts("2026-01-13T13:30:00Z");
        let c = ts("2026-01-17T14:00:00Z");
        let events = vec![ReleaseEvent {
            program: BLS_CPI,
            released_at: rel,
            reference: None,
            label: None,
        }];
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(310.5),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 1);
        assert_eq!(evidence_of(&deltas[0]), Some(KnownAtEvidence::Capture));
        let SegmentDelta::New(seg) = &deltas[0] else {
            panic!("expected New");
        };
        assert_eq!(seg.known_at, c);
        assert!(seg.vintage_id.starts_with("bls.c-20260117T140000Z-"));
        assert_eq!(seg.vintage_id.len(), 87);
    }

    #[test]
    fn rule_l_revision_at_next_release() {
        let prior = VintageSegment {
            series_id: "bls:CUUR0000SA0".into(),
            observation_date: date(2025, 12, 1),
            value: 310.5,
            is_preliminary: false,
            known_at: ts("2026-01-13T13:30:00Z"),
            known_at_basis: KnownAtBasis::Official,
            first_seen: ts("2026-01-13T13:45:00Z"),
            last_seen: ts("2026-01-13T13:45:00Z"),
            realtime_end: None,
            vintage_id: "bls.l-20260113T133000Z-aaaa".into(),
        };
        let next_rel = ts("2026-02-11T13:30:00Z");
        let c = ts("2026-02-11T13:40:00Z");
        let events = vec![ReleaseEvent {
            program: BLS_CPI,
            released_at: next_rel,
            reference: None,
            label: None,
        }];
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(310.9),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[prior], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 2);
        assert!(matches!(
            &deltas[0],
            SegmentDelta::Close { realtime_end, .. } if *realtime_end == next_rel
        ));
        assert!(matches!(
            &deltas[1],
            SegmentDelta::New(s) if s.known_at == next_rel
        ));
    }

    #[test]
    fn off_schedule_change_uses_capture() {
        let prior = VintageSegment {
            series_id: "bls:CUUR0000SA0".into(),
            observation_date: date(2025, 12, 1),
            value: 310.9,
            is_preliminary: false,
            known_at: ts("2026-02-11T13:30:00Z"),
            known_at_basis: KnownAtBasis::Official,
            first_seen: ts("2026-02-11T13:40:00Z"),
            last_seen: ts("2026-02-11T13:40:00Z"),
            realtime_end: None,
            vintage_id: "bls.l-20260211T133000Z-bbbb".into(),
        };
        let events = vec![ReleaseEvent {
            program: BLS_CPI,
            released_at: ts("2026-02-11T13:30:00Z"),
            reference: None,
            label: None,
        }];
        let c = ts("2026-02-12T10:00:00Z");
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(311.2),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[prior], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 2);
        assert_eq!(evidence_of(&deltas[1]), Some(KnownAtEvidence::Capture));
        assert!(matches!(&deltas[1], SegmentDelta::New(s) if s.known_at == c));
    }

    #[test]
    fn identical_recapture_extends() {
        let prior = VintageSegment {
            series_id: "bls:CUUR0000SA0".into(),
            observation_date: date(2025, 12, 1),
            value: 310.9,
            is_preliminary: false,
            known_at: ts("2026-02-11T13:30:00Z"),
            known_at_basis: KnownAtBasis::Official,
            first_seen: ts("2026-02-11T13:40:00Z"),
            last_seen: ts("2026-02-11T13:40:00Z"),
            realtime_end: None,
            vintage_id: "bls.l-20260211T133000Z-bbbb".into(),
        };
        let c = ts("2026-02-12T10:00:00Z");
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_CPI],
            releases: &[],
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2025, 12, 1),
                period_label: "2025|M12".into(),
                value: Some(310.9),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(std::slice::from_ref(&prior), &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 1);
        assert!(matches!(
            &deltas[0],
            SegmentDelta::Extend { vintage_id, last_seen, .. }
                if *vintage_id == prior.vintage_id && *last_seen == c
        ));
    }

    #[test]
    fn eia_three_hour_gap() {
        let rel = ts("2026-12-02T15:30:00Z");
        let events = vec![ReleaseEvent {
            program: EIA_WPSR,
            released_at: rel,
            reference: None,
            label: None,
        }];
        let ctx = EvidenceCtx {
            provider_id: "eia",
            class: RevisionClass::Revisable,
            programs: &[EIA_WPSR],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(3),
        };
        let make_cap = |c: Timestamp| UsCapture {
            series_id: sid("eia:PET.WCESTUS1.W"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2026, 11, 23),
                period_label: "2026-11-27".into(),
                value: Some(420_000.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut d1 = UsDiagnostics::default();
        let deltas_in = fold_us_capture(
            &[],
            &make_cap(rel.checked_add(SignedDuration::from_mins(150)).unwrap()),
            &ctx,
            &mut d1,
        )
        .unwrap();
        assert_eq!(
            evidence_of(&deltas_in[0]),
            Some(KnownAtEvidence::CalendarLatest)
        );

        let mut d2 = UsDiagnostics::default();
        let deltas_out = fold_us_capture(
            &[],
            &make_cap(rel.checked_add(SignedDuration::from_mins(210)).unwrap()),
            &ctx,
            &mut d2,
        )
        .unwrap();
        assert_eq!(evidence_of(&deltas_out[0]), Some(KnownAtEvidence::Capture));
    }

    #[test]
    fn rule_f_cftc_delayed_release_backfill() {
        let delayed =
            local_release(date(2026, 12, 28), time(15, 30, 0, 0), "America/New_York").unwrap();
        assert_eq!(delayed, ts("2026-12-28T20:30:00Z"));
        let nominal_friday = ts("2026-12-25T20:30:00Z");
        let as_of_tue = date(2026, 12, 22);
        let obs_mon = iso_week_monday(as_of_tue).unwrap();
        assert_eq!(obs_mon, date(2026, 12, 21));

        let events = vec![ReleaseEvent {
            program: CFTC_COT,
            released_at: delayed,
            reference: Some(as_of_tue),
            label: Some("Holiday-delayed COT".into()),
        }];
        let ctx = EvidenceCtx {
            provider_id: "cftc_cot",
            class: RevisionClass::FrozenPerPublication,
            programs: &[CFTC_COT],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("cftc:legacy/fo/102741/noncomm_net"),
            captured_at: ts("2027-03-01T12:00:00Z"),
            rows: vec![UsRow {
                observation_date: obs_mon,
                period_label: "2026-12-22T00:00:00.000".into(),
                value: Some(12_345.0),
                is_preliminary: false,
                pub_key: Some(as_of_tue),
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 1);
        assert_eq!(
            evidence_of(&deltas[0]),
            Some(KnownAtEvidence::CalendarReference)
        );
        let SegmentDelta::New(seg) = &deltas[0] else {
            panic!("expected New");
        };
        assert_eq!(seg.known_at, delayed);
        assert_ne!(seg.known_at, nominal_friday);
        assert!(seg.vintage_id.starts_with("cftc_cot.f-20261228T203000Z-"));
        assert_eq!(seg.observation_date, date(2026, 12, 21));
    }

    #[test]
    fn frozen_violation_detected() {
        let r1 = ts("2026-12-04T20:30:00Z");
        let r2 = ts("2026-12-11T20:30:00Z");
        let c = ts("2026-12-14T16:00:00Z");
        let prior = VintageSegment {
            series_id: "cftc:legacy/fo/102741/noncomm_net".into(),
            observation_date: date(2026, 11, 30),
            value: 500.0,
            is_preliminary: false,
            known_at: r1,
            known_at_basis: KnownAtBasis::Official,
            first_seen: ts("2026-12-04T21:00:00Z"),
            last_seen: ts("2026-12-04T21:00:00Z"),
            realtime_end: None,
            vintage_id: "cftc_cot.f-20261204T203000Z-abcd".into(),
        };
        let events = vec![
            ReleaseEvent {
                program: CFTC_COT,
                released_at: r1,
                reference: Some(date(2026, 12, 1)),
                label: None,
            },
            ReleaseEvent {
                program: CFTC_COT,
                released_at: r2,
                reference: Some(date(2026, 12, 8)),
                label: None,
            },
        ];
        let ctx = EvidenceCtx {
            provider_id: "cftc_cot",
            class: RevisionClass::FrozenPerPublication,
            programs: &[CFTC_COT],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("cftc:legacy/fo/102741/noncomm_net"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2026, 11, 30),
                period_label: "2026-12-01T00:00:00.000".into(),
                value: Some(550.0),
                is_preliminary: false,
                pub_key: Some(date(2026, 12, 1)),
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[prior], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(diag.frozen_violations, 1);
        assert_eq!(deltas.len(), 2);
        assert!(matches!(
            &deltas[0],
            SegmentDelta::Close { realtime_end, .. } if *realtime_end == c
        ));
        let SegmentDelta::New(seg) = &deltas[1] else {
            panic!("expected New");
        };
        assert_eq!(seg.known_at, c);
        assert_ne!(seg.known_at, r2);
        assert!(seg.vintage_id.starts_with("cftc_cot.c-20261214T160000Z-"));
        assert_eq!(evidence_of(&deltas[1]), Some(KnownAtEvidence::Capture));
    }

    #[test]
    fn rule_l_unconfirmed_later_release_forces_capture() {
        let src = CandidateReleases(vec![
            CalendarCandidate {
                program: BLS_ANY,
                event_key: "e1".into(),
                version_known_at: ts("2026-11-01T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-12-03T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-12-03T20:00:00Z")],
                reference: None,
                label: None,
            },
            CalendarCandidate {
                program: BLS_ANY,
                event_key: "e2".into(),
                version_known_at: ts("2026-11-01T00:00:00Z"),
                schedule: ScheduleInstant::Utc(ts("2026-12-04T13:30:00Z")),
                terminal: false,
                confirmed_at: vec![ts("2026-12-04T20:00:00Z")],
                reference: None,
                label: None,
            },
        ]);
        let prior = VintageSegment {
            series_id: "bls:CES0000000001".into(),
            observation_date: date(2026, 11, 1),
            value: 158_000.0,
            is_preliminary: false,
            known_at: ts("2026-12-02T00:00:00Z"),
            known_at_basis: KnownAtBasis::Fetch,
            first_seen: ts("2026-12-02T00:00:00Z"),
            last_seen: ts("2026-12-02T00:00:00Z"),
            realtime_end: None,
            vintage_id: "bls.c-20261202T000000Z-1111".into(),
        };

        // Capture 1: E2 happened but unconfirmed -> pending blocks Rule L at E1 -> Capture.
        let c1 = ts("2026-12-04T13:45:00Z");
        let mut d1 = UsDiagnostics::default();
        let col1 = collect_releases(
            &src,
            "bls",
            RevisionClass::Revisable,
            &[BLS_ANY],
            c1,
            None,
            &mut d1,
        );
        let ctx1 = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_ANY],
            releases: &col1.events,
            pending: &col1.pending,
            max_gap: col1.max_gap,
        };
        let cap1 = UsCapture {
            series_id: sid("bls:CES0000000001"),
            captured_at: c1,
            rows: vec![UsRow {
                observation_date: date(2026, 11, 1),
                period_label: "2026|M11".into(),
                value: Some(158_200.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let deltas1 = fold_us_capture(std::slice::from_ref(&prior), &cap1, &ctx1, &mut d1).unwrap();
        let SegmentDelta::New(s1) = &deltas1[1] else {
            panic!("expected New");
        };
        assert_eq!(s1.known_at, c1);
        assert!(s1.vintage_id.starts_with("bls.c-20261204T134500Z-"));
        assert_eq!(evidence_of(&deltas1[1]), Some(KnownAtEvidence::Capture));

        // Capture 2: E2 now confirmed -> CalendarLatest at E2.
        let c2 = ts("2026-12-04T21:00:00Z");
        let mut d2 = UsDiagnostics::default();
        let col2 = collect_releases(
            &src,
            "bls",
            RevisionClass::Revisable,
            &[BLS_ANY],
            c2,
            None,
            &mut d2,
        );
        let ctx2 = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[BLS_ANY],
            releases: &col2.events,
            pending: &col2.pending,
            max_gap: col2.max_gap,
        };
        let cap2 = UsCapture {
            captured_at: c2,
            ..cap1
        };
        let deltas2 = fold_us_capture(&[prior], &cap2, &ctx2, &mut d2).unwrap();
        let SegmentDelta::New(s2) = &deltas2[1] else {
            panic!("expected New");
        };
        assert_eq!(s2.known_at, ts("2026-12-04T13:30:00Z"));
        assert_eq!(
            evidence_of(&deltas2[1]),
            Some(KnownAtEvidence::CalendarLatest)
        );
    }

    #[test]
    fn rule_c_same_instant_guard() {
        let c = ts("2026-05-01T12:00:00Z");
        let prior = VintageSegment {
            series_id: "bls:CUUR0000SA0".into(),
            observation_date: date(2026, 4, 1),
            value: 300.0,
            is_preliminary: false,
            known_at: c,
            known_at_basis: KnownAtBasis::Fetch,
            first_seen: c,
            last_seen: c,
            realtime_end: None,
            vintage_id: "bls.c-20260501T120000Z-1111".into(),
        };
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[],
            releases: &[],
            pending: &[],
            max_gap: SignedDuration::ZERO,
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2026, 4, 1),
                period_label: "2026|M04".into(),
                value: Some(301.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[prior], &cap, &ctx, &mut diag).unwrap();
        assert!(deltas.is_empty());
        assert_eq!(diag.same_instant_conflicts, 1);
    }

    #[test]
    fn older_publication_skipped() {
        let r_sep = ts("2026-10-14T18:00:00Z");
        let r_oct = ts("2026-11-12T18:00:00Z");
        let prior = VintageSegment {
            series_id: "fiscal:mts1/deficit".into(),
            observation_date: date(2026, 8, 1),
            value: 99.0,
            is_preliminary: false,
            known_at: r_oct,
            known_at_basis: KnownAtBasis::Official,
            first_seen: ts("2026-11-13T00:00:00Z"),
            last_seen: ts("2026-11-13T00:00:00Z"),
            realtime_end: None,
            vintage_id: "fiscal_data.f-20261112T180000Z-aaaa".into(),
        };
        let events = vec![
            ReleaseEvent {
                program: FISCAL_MTS,
                released_at: r_sep,
                reference: Some(date(2026, 9, 30)),
                label: None,
            },
            ReleaseEvent {
                program: FISCAL_MTS,
                released_at: r_oct,
                reference: Some(date(2026, 10, 31)),
                label: None,
            },
        ];
        let ctx = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap = UsCapture {
            series_id: sid("fiscal:mts1/deficit"),
            captured_at: ts("2026-11-14T00:00:00Z"),
            rows: vec![UsRow {
                observation_date: date(2026, 8, 1),
                period_label: "FY 2026|August".into(),
                value: Some(100.0),
                is_preliminary: false,
                pub_key: Some(date(2026, 9, 30)),
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[prior], &cap, &ctx, &mut diag).unwrap();
        assert!(deltas.is_empty());
        assert_eq!(diag.frozen_violations, 0);
    }

    fn mts_two_report_fixture() -> (UsCapture, Vec<ReleaseEvent>, Timestamp, Timestamp) {
        let r_sep = ts("2026-10-14T18:00:00Z");
        let r_oct = ts("2026-11-12T18:00:00Z");
        let events = vec![
            ReleaseEvent {
                program: FISCAL_MTS,
                released_at: r_sep,
                reference: Some(date(2026, 9, 30)),
                label: None,
            },
            ReleaseEvent {
                program: FISCAL_MTS,
                released_at: r_oct,
                reference: Some(date(2026, 10, 31)),
                label: None,
            },
        ];
        let cap = UsCapture {
            series_id: sid("fiscal:mts1/deficit"),
            captured_at: ts("2026-11-15T12:00:00Z"),
            rows: vec![
                UsRow {
                    observation_date: date(2026, 8, 1),
                    period_label: "FY 2026|August".into(),
                    value: Some(100.0),
                    is_preliminary: false,
                    pub_key: Some(date(2026, 9, 30)),
                },
                UsRow {
                    observation_date: date(2026, 8, 1),
                    period_label: "FY 2026|August".into(),
                    value: Some(99.0),
                    is_preliminary: false,
                    pub_key: Some(date(2026, 10, 31)),
                },
            ],
        };
        (cap, events, r_sep, r_oct)
    }

    #[test]
    fn mts_backfill_rebuilds_revisions() {
        let (cap, events, r_sep, r_oct) = mts_two_report_fixture();
        let ctx = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        assert_eq!(deltas.len(), 3);
        assert!(
            matches!(&deltas[0], SegmentDelta::New(s) if s.known_at == r_sep && s.value == 100.0)
        );
        assert!(
            matches!(&deltas[1], SegmentDelta::Close { realtime_end, .. } if *realtime_end == r_oct)
        );
        assert!(
            matches!(&deltas[2], SegmentDelta::New(s) if s.known_at == r_oct && s.value == 99.0)
        );
        assert_eq!(
            evidence_of(&deltas[0]),
            Some(KnownAtEvidence::CalendarReference)
        );
        assert_eq!(
            evidence_of(&deltas[2]),
            Some(KnownAtEvidence::CalendarReference)
        );
        if let SegmentDelta::New(s) = &deltas[0] {
            assert!(s.vintage_id.starts_with("fiscal_data.f-"));
        }
        if let SegmentDelta::New(s) = &deltas[2] {
            assert!(s.vintage_id.starts_with("fiscal_data.f-"));
        }

        // Identical third report gives Extend.
        let mut stored = Vec::new();
        apply_deltas(&mut stored, &deltas);
        let open = open_segments(&stored);
        let r_nov = ts("2026-12-12T18:00:00Z");
        let mut events3 = events;
        events3.push(ReleaseEvent {
            program: FISCAL_MTS,
            released_at: r_nov,
            reference: Some(date(2026, 11, 30)),
            label: None,
        });
        let ctx3 = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &events3,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let cap3 = UsCapture {
            series_id: sid("fiscal:mts1/deficit"),
            captured_at: ts("2026-12-13T12:00:00Z"),
            rows: vec![UsRow {
                observation_date: date(2026, 8, 1),
                period_label: "FY 2026|August".into(),
                value: Some(99.0),
                is_preliminary: false,
                pub_key: Some(date(2026, 11, 30)),
            }],
        };
        let deltas3 = fold_us_capture(&open, &cap3, &ctx3, &mut diag).unwrap();
        assert_eq!(deltas3.len(), 1);
        assert!(matches!(&deltas3[0], SegmentDelta::Extend { .. }));
    }

    #[test]
    fn mts_refold_is_idempotent() {
        let (cap, events, _r_sep, _r_oct) = mts_two_report_fixture();
        let ctx = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let mut diag = UsDiagnostics::default();
        let first = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        let mut stored = Vec::new();
        apply_deltas(&mut stored, &first);
        let open = open_segments(&stored);

        let cap2 = UsCapture {
            captured_at: ts("2026-11-20T12:00:00Z"),
            ..cap
        };
        let mut diag2 = UsDiagnostics::default();
        let second = fold_us_capture(&open, &cap2, &ctx, &mut diag2).unwrap();
        assert_eq!(second.len(), 1);
        assert!(matches!(&second[0], SegmentDelta::Extend { .. }));
        assert_eq!(diag2.frozen_violations, 0);
    }

    #[test]
    fn mts_refold_is_idempotent_without_calendar() {
        let (cap, _events, _r_sep, _r_oct) = mts_two_report_fixture();
        let no_rel = NoReleases;
        let sel = no_rel.releases(
            FISCAL_MTS,
            ts("2026-01-01T00:00:00Z"),
            cap.captured_at,
            cap.captured_at,
        );
        let ctx = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &sel.events,
            pending: &sel.pending,
            max_gap: SignedDuration::from_hours(72),
        };
        let mut diag1 = UsDiagnostics::default();
        let first = fold_us_capture(&[], &cap, &ctx, &mut diag1).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(diag1.superseded_rows, 1);
        let SegmentDelta::New(seg) = &first[0] else {
            panic!("expected New");
        };
        assert_eq!(seg.value, 99.0);
        assert!(seg.vintage_id.starts_with("fiscal_data.c-"));

        let mut stored = Vec::new();
        apply_deltas(&mut stored, &first);
        let open = open_segments(&stored);
        let cap2 = UsCapture {
            captured_at: ts("2026-11-20T12:00:00Z"),
            ..cap
        };
        let mut diag2 = UsDiagnostics::default();
        let second = fold_us_capture(&open, &cap2, &ctx, &mut diag2).unwrap();
        assert_eq!(second.len(), 1);
        assert!(matches!(&second[0], SegmentDelta::Extend { .. }));
        assert_eq!(diag2.frozen_violations, 0);
    }

    #[test]
    fn mts_transform_single_visible() {
        let (cap, events, r_sep, r_oct) = mts_two_report_fixture();
        let ctx = EvidenceCtx {
            provider_id: "fiscal_data",
            class: RevisionClass::FrozenPerPublication,
            programs: &[FISCAL_MTS],
            releases: &events,
            pending: &[],
            max_gap: SignedDuration::from_hours(72),
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        let obs = observations_from_deltas(&deltas, &pid("fiscal_data")).unwrap();
        assert_eq!(obs.len(), 2);
        assert_eq!(obs[0].value, 100.0);
        assert_eq!(obs[0].known_at, r_sep);
        assert_eq!(obs[0].realtime_end, Some(r_oct));
        assert_eq!(obs[1].value, 99.0);
        assert_eq!(obs[1].known_at, r_oct);
        assert_eq!(obs[1].realtime_end, None);

        let before_oct = r_oct.checked_sub(SignedDuration::from_secs(1)).unwrap();
        let after_oct = r_oct
            .checked_add(SignedDuration::from_hours(24 * 30))
            .unwrap();

        let vis_before: Vec<_> = obs
            .iter()
            .filter(|o| o.is_visible_as_of(before_oct))
            .collect();
        assert_eq!(vis_before.len(), 1);
        assert_eq!(vis_before[0].value, 100.0);

        let vis_at: Vec<_> = obs.iter().filter(|o| o.is_visible_as_of(r_oct)).collect();
        assert_eq!(vis_at.len(), 1);
        assert_eq!(vis_at[0].value, 99.0);

        let vis_after: Vec<_> = obs
            .iter()
            .filter(|o| o.is_visible_as_of(after_oct))
            .collect();
        assert_eq!(vis_after.len(), 1);
        assert_eq!(vis_after[0].value, 99.0);
    }

    #[test]
    fn vintage_ids_unique_per_series() {
        let mut rng = SmallRng::seed_from_u64(0x5EED_0034);
        let series_id = sid("fiscal:mts1/deficit");
        let obs_date = date(2026, 6, 1);

        let mut base_sec = ts("2026-07-01T00:00:00Z").as_second();
        let mut stored: Vec<VintageSegment> = Vec::new();
        let mut seen_ids = std::collections::HashSet::new();

        for step in 0..10_000_usize {
            let delta_s: i64 = rng.random_range(1..=3600);
            base_sec += delta_s;
            let c = Timestamp::from_second(base_sec).unwrap();
            let val = f64::from(rng.random_range(0..20));
            let prelim = rng.random_bool(0.2);

            let mut events = Vec::new();
            if rng.random_bool(0.3) {
                let rel_offset: i64 = rng.random_range(1..=1800);
                let r = Timestamp::from_second(base_sec - rel_offset).unwrap();
                events.push(ReleaseEvent {
                    program: FISCAL_MTS,
                    released_at: r,
                    reference: None,
                    label: None,
                });
            }
            let ctx = EvidenceCtx {
                provider_id: "fiscal_data",
                class: RevisionClass::Revisable,
                programs: &[FISCAL_MTS],
                releases: &events,
                pending: &[],
                max_gap: SignedDuration::from_hours(72),
            };
            let cap = UsCapture {
                series_id: series_id.clone(),
                captured_at: c,
                rows: vec![UsRow {
                    observation_date: obs_date,
                    period_label: "FY 2026|June".into(),
                    value: Some(val),
                    is_preliminary: prelim,
                    pub_key: None,
                }],
            };
            let open = open_segments(&stored);
            let mut diag = UsDiagnostics::default();
            let deltas = fold_us_capture(&open, &cap, &ctx, &mut diag).unwrap();
            for d in &deltas {
                if let SegmentDelta::New(seg) = d {
                    assert!(
                        seg.vintage_id.len() <= 128,
                        "vintage_id too long at step {step}"
                    );
                    assert!(
                        seen_ids.insert(seg.vintage_id.clone()),
                        "duplicate vintage_id at step {step}: {}",
                        seg.vintage_id
                    );
                }
            }
            apply_deltas(&mut stored, &deltas);
            // Keep stored bounded to open segments to keep 10k steps fast.
            stored.retain(|s| s.realtime_end.is_none());
        }
        assert!(!seen_ids.is_empty());
    }

    #[test]
    fn transform_data_respects_as_of() {
        let c = ts("2026-05-10T12:00:00Z");
        let ctx = EvidenceCtx {
            provider_id: "bls",
            class: RevisionClass::Revisable,
            programs: &[],
            releases: &[],
            pending: &[],
            max_gap: SignedDuration::ZERO,
        };
        let cap = UsCapture {
            series_id: sid("bls:CUUR0000SA0"),
            captured_at: c,
            rows: vec![UsRow {
                observation_date: date(2026, 4, 1),
                period_label: "2026|M04".into(),
                value: Some(315.0),
                is_preliminary: false,
                pub_key: None,
            }],
        };
        let mut diag = UsDiagnostics::default();
        let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
        let mut obs = observations_from_deltas(&deltas, &pid("bls")).unwrap();
        let cutoff = ts("2026-05-09T12:00:00Z");
        obs.retain(|o| o.is_visible_as_of(cutoff));
        assert!(obs.is_empty());
    }

    #[test]
    fn at_most_one_visible_per_date() {
        let mut rng = SmallRng::seed_from_u64(0xABCD_0034);
        let prov = pid("fiscal_data");

        for _ in 0..1_000 {
            let n_pubs = rng.random_range(1..=5);
            let mut rows = Vec::new();
            let mut events = Vec::new();
            let mut rel_sec = ts("2026-01-10T18:00:00Z").as_second();

            for k in 0..n_pubs {
                let pub_day = date(2026, (k + 1) as i8, 28);
                rel_sec += rng.random_range(86_400..=86_400 * 10);
                if rng.random_bool(0.7) {
                    events.push(ReleaseEvent {
                        program: FISCAL_MTS,
                        released_at: Timestamp::from_second(rel_sec).unwrap(),
                        reference: Some(pub_day),
                        label: None,
                    });
                }
                rows.push(UsRow {
                    observation_date: date(2026, 1, 1),
                    period_label: "FY 2026|January".into(),
                    value: Some(f64::from(rng.random_range(1..1000))),
                    is_preliminary: false,
                    pub_key: Some(pub_day),
                });
            }
            let c = Timestamp::from_second(rel_sec + 3600).unwrap();
            let ctx = EvidenceCtx {
                provider_id: "fiscal_data",
                class: RevisionClass::FrozenPerPublication,
                programs: &[FISCAL_MTS],
                releases: &events,
                pending: &[],
                max_gap: SignedDuration::from_hours(72),
            };
            let cap = UsCapture {
                series_id: sid("fiscal:mts1/deficit"),
                captured_at: c,
                rows,
            };
            let mut diag = UsDiagnostics::default();
            let deltas = fold_us_capture(&[], &cap, &ctx, &mut diag).unwrap();
            let obs = observations_from_deltas(&deltas, &prov).unwrap();

            let mut probes = Vec::new();
            for o in &obs {
                probes.push(o.known_at);
                probes.push(
                    o.known_at
                        .checked_sub(SignedDuration::from_secs(1))
                        .unwrap(),
                );
                if let Some(end) = o.realtime_end {
                    probes.push(end);
                }
            }
            for probe in probes {
                let visible_count = obs.iter().filter(|o| o.is_visible_as_of(probe)).count();
                assert!(
                    visible_count <= 1,
                    "saw {visible_count} visible observations at {probe}"
                );
            }
        }
    }

    #[test]
    fn evidence_of_tags() {
        let make_new = |vid: &str| {
            SegmentDelta::New(VintageSegment {
                series_id: "bls:CUUR0000SA0".into(),
                observation_date: date(2026, 1, 1),
                value: 1.0,
                is_preliminary: false,
                known_at: ts("2026-02-01T00:00:00Z"),
                known_at_basis: KnownAtBasis::Official,
                first_seen: ts("2026-02-01T00:00:00Z"),
                last_seen: ts("2026-02-01T00:00:00Z"),
                realtime_end: None,
                vintage_id: vid.to_owned(),
            })
        };
        assert_eq!(
            evidence_of(&make_new("cftc_cot.f-20260201T000000Z-abc")),
            Some(KnownAtEvidence::CalendarReference)
        );
        assert_eq!(
            evidence_of(&make_new("bls.l-20260201T000000Z-abc")),
            Some(KnownAtEvidence::CalendarLatest)
        );
        assert_eq!(
            evidence_of(&make_new("fiscal_data.c-20260201T000000Z-abc")),
            Some(KnownAtEvidence::Capture)
        );
        assert_eq!(evidence_of(&make_new("fred.r-20260201T000000Z-abc")), None);
        assert_eq!(
            evidence_of(&make_new("cftc_cot.s-20260201T000000Z-abc")),
            None
        );
        assert_eq!(
            evidence_of(&SegmentDelta::Extend {
                observation_date: date(2026, 1, 1),
                vintage_id: "bls.l-20260201T000000Z-abc".into(),
                last_seen: ts("2026-02-01T00:00:00Z"),
            }),
            None
        );
        assert_eq!(
            evidence_of(&SegmentDelta::Close {
                observation_date: date(2026, 1, 1),
                vintage_id: "bls.l-20260201T000000Z-abc".into(),
                realtime_end: ts("2026-02-02T00:00:00Z"),
            }),
            None
        );
        assert_eq!(
            evidence_of(&SegmentDelta::Ignored {
                observation_date: date(2026, 1, 1),
            }),
            None
        );
    }

    #[test]
    fn is_late_vectors() {
        let t = ts("2026-05-12T12:30:00Z");
        let evs = vec![
            ReleaseEvent {
                program: BLS_CPI,
                released_at: t,
                reference: None,
                label: None,
            },
            ReleaseEvent {
                program: BLS_ANY,
                released_at: t,
                reference: None,
                label: None,
            },
            ReleaseEvent {
                program: BEA_ANY,
                released_at: t,
                reference: None,
                label: None,
            },
        ];
        let before_t = t.checked_sub(SignedDuration::from_hours(24)).unwrap();
        let after_t = t.checked_add(SignedDuration::from_mins(10)).unwrap();
        let plus_2h01m = t.checked_add(SignedDuration::from_mins(121)).unwrap();
        let plus_1h59m = t.checked_add(SignedDuration::from_mins(119)).unwrap();

        assert!(is_late(&[BLS_CPI], &evs, Some(before_t), plus_2h01m));
        assert!(!is_late(&[BLS_CPI], &evs, Some(before_t), plus_1h59m));
        assert!(!is_late(&[BLS_CPI], &evs, Some(after_t), plus_2h01m));
        assert!(!is_late(&[], &evs, Some(before_t), plus_2h01m));
        assert!(!is_late(
            &[BLS_ANY, BEA_ANY],
            &evs,
            Some(before_t),
            plus_2h01m
        ));
    }

    #[test]
    fn closed_program_list_excludes_eia_wngsr_and_slug_works() {
        assert!(!ALL_PROGRAMS.contains(&ReleaseProgramId("eia.wngsr")));
        assert_eq!(slug("Marketable"), "marketable");
        assert_eq!(slug("Treasury Bills"), "treasury_bills");
        assert_eq!(slug("  Non-marketable! "), "non_marketable");
        let sr = StaticReleases(vec![]);
        assert!(sr
            .releases(
                BLS_CPI,
                ts("2026-01-01T00:00:00Z"),
                ts("2026-01-02T00:00:00Z"),
                ts("2026-01-02T00:00:00Z")
            )
            .events
            .is_empty());
    }
}
