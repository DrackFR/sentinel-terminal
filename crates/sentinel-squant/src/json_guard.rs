//! Anti-JSON gate for control payloads (Rules S3, D4).
//!
//! Control-plane JSON (job arguments, host-call payloads, worker frames) must never carry
//! analytical rows: any JSON array longer than [`sentinel_core::ARROW_ONLY_ROW_THRESHOLD`]
//! is rejected with [`SQuantError::JsonAnalyticalPayloadForbidden`].

use serde_json::Value;

use crate::SQuantError;

/// Maximum size of `JobSpec::args_json`.
pub const MAX_ARGS_BYTES: usize = 64 * 1024;
/// Maximum size of a host-call request or reply payload.
pub const MAX_HOST_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Checks size, JSON validity and the row threshold of a control payload.
///
/// An empty payload is accepted (means "no arguments"). Non-JSON payloads are rejected as
/// [`SQuantError::InvalidJobSpec`] when `require_json` is set, otherwise accepted unchecked
/// (opaque bytes for host services).
pub fn check_control_payload(
    bytes: &[u8],
    max: usize,
    require_json: bool,
) -> Result<(), SQuantError> {
    if bytes.len() > max {
        return Err(SQuantError::ControlPayloadTooLarge {
            len: bytes.len(),
            max,
        });
    }
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    match serde_json::from_slice::<Value>(bytes) {
        Ok(value) => check_value(&value),
        Err(e) if require_json => Err(SQuantError::InvalidJobSpec(format!(
            "control payload is not valid JSON: {e}"
        ))),
        Err(_) => Ok(()),
    }
}

/// Rejects any JSON array longer than the Arrow-only threshold, at any depth.
pub fn check_value(value: &Value) -> Result<(), SQuantError> {
    let threshold = sentinel_core::ARROW_ONLY_ROW_THRESHOLD;
    let mut stack = vec![value];
    while let Some(v) = stack.pop() {
        match v {
            Value::Array(items) => {
                if items.len() > threshold {
                    return Err(SQuantError::JsonAnalyticalPayloadForbidden {
                        elements: items.len(),
                        threshold,
                    });
                }
                stack.extend(items.iter());
            }
            Value::Object(map) => {
                if map.len() > threshold {
                    return Err(SQuantError::JsonAnalyticalPayloadForbidden {
                        elements: map.len(),
                        threshold,
                    });
                }
                stack.extend(map.values());
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn small_payloads_pass() {
        check_control_payload(
            br#"{"window": 20, "figis": ["A", "B"]}"#,
            MAX_ARGS_BYTES,
            true,
        )
        .unwrap();
        check_control_payload(b"", MAX_ARGS_BYTES, true).unwrap();
        check_control_payload(&[0xff, 0x00], MAX_HOST_PAYLOAD_BYTES, false).unwrap();
    }

    #[test]
    fn row_arrays_are_forbidden_at_any_depth() {
        let rows: Vec<u32> = (0..1_001).collect();
        let nested = serde_json::json!({"data": {"rows": rows}});
        let bytes = serde_json::to_vec(&nested).unwrap();
        assert!(matches!(
            check_control_payload(&bytes, MAX_HOST_PAYLOAD_BYTES, true),
            Err(SQuantError::JsonAnalyticalPayloadForbidden {
                elements: 1_001,
                ..
            })
        ));
        let ok: Vec<u32> = (0..1_000).collect();
        check_control_payload(&serde_json::to_vec(&ok).unwrap(), MAX_ARGS_BYTES, true).unwrap();
    }

    #[test]
    fn size_and_validity_limits() {
        let big = vec![b' '; MAX_ARGS_BYTES + 1];
        assert!(matches!(
            check_control_payload(&big, MAX_ARGS_BYTES, true),
            Err(SQuantError::ControlPayloadTooLarge { .. })
        ));
        assert!(matches!(
            check_control_payload(b"{nope", MAX_ARGS_BYTES, true),
            Err(SQuantError::InvalidJobSpec(_))
        ));
    }
}
