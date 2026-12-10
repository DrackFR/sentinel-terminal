//! `COMM` (commodity product catalogue), `CT` (contract table) and `CFVL` (futures-based
//! swaps matrix), ported from PersonalBB `commcatalog.py` / `commcurve.py`.
//!
//! * Month contracts of the US/EU roots come from Yahoo (`CLF27.NYM`, **personal use**,
//!   delayed); B3 roots (agri, and every B3 future in `CT`: DI1, DOL, IND…) come from the
//!   brapi Pro term structure (settlements). ICE-only roots (ICE Brent/WTI, Gasoil, TTF,
//!   EUA) have no Sentinel source: their rows and the cells that need them stay "—".
//! * Contract expiries come from the exchange rule (weekday calendar), flagged
//!   `expiry_rule = 1`; brapi gives the real B3 expiry.
//! * CFVL: each cell is the average, over the weekdays of a tenor, of the reference
//!   contract of each day (nearby, or the delivery month for gas/dairy), then spreads,
//!   cracks and ratios of those averages; no model.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use jiff::civil::{Date, Weekday};
use jiff::{Timestamp, ToSpan};
use sentinel_core::shp1::{BoardReq, BoardResp, TableBuilder, INVALID_ARGUMENT};
use sentinel_providers::brapi::derivs::BRAPI;
use sentinel_providers::personal::yahoo::MAX_QUOTE_BATCH;

use super::{fmt_num, missing, param, source_of, unavailable, BoardResult, BoardService};
use crate::ingest::source::provider_error_code;

const YAHOO: &str = "yahoo";
const ALL: &str = "FGHJKMNQUVXZ";
const GAL: f64 = 42.0;
const BBL_T_GASOIL: f64 = 7.45;
const MWH_MMBTU: f64 = 3.412_142;
/// A price older than this is not "fresh" (left out of curves and of COMM).
const FRESH_DAYS: i32 = 10;

/// Where a root's month contracts come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    /// Yahoo with this exchange suffix.
    Yahoo(&'static str),
    B3,
    /// ICE only (no Sentinel source).
    Ice,
}

/// One commodity root of the catalogue.
#[derive(Debug, Clone, Copy)]
pub struct Root {
    pub root: &'static str,
    pub src: Src,
    pub cyc: &'static str,
    pub yrs: i32,
    pub name: &'static str,
    pub cls: &'static str,
    pub ex: &'static str,
    pub loc: &'static str,
    pub unit: &'static str,
    pub cur: &'static str,
    pub size: &'static str,
    pub tick: f64,
    pub roll: &'static str,
    /// Priced by its own delivery month (gas, dairy) instead of the nearby contract.
    pub month_conv: bool,
    /// Months a day's nearby contract may lie ahead.
    pub gap: i32,
    pub alias: &'static [&'static str],
}

#[allow(clippy::too_many_arguments)]
const fn y(
    root: &'static str,
    sfx: &'static str,
    cyc: &'static str,
    yrs: i32,
    name: &'static str,
    cls: &'static str,
    ex: &'static str,
    loc: &'static str,
    unit: &'static str,
    cur: &'static str,
    size: &'static str,
    tick: f64,
    roll: &'static str,
    month_conv: bool,
    gap: i32,
    alias: &'static [&'static str],
) -> Root {
    Root {
        root,
        src: Src::Yahoo(sfx),
        cyc,
        yrs,
        name,
        cls,
        ex,
        loc,
        unit,
        cur,
        size,
        tick,
        roll,
        month_conv,
        gap,
        alias,
    }
}

#[allow(clippy::too_many_arguments)]
const fn ice(
    root: &'static str,
    name: &'static str,
    cls: &'static str,
    ex: &'static str,
    loc: &'static str,
    unit: &'static str,
    cur: &'static str,
    size: &'static str,
    tick: f64,
    roll: &'static str,
    month_conv: bool,
    gap: i32,
    alias: &'static [&'static str],
) -> Root {
    Root {
        root,
        src: Src::Ice,
        cyc: ALL,
        yrs: 3,
        name,
        cls,
        ex,
        loc,
        unit,
        cur,
        size,
        tick,
        roll,
        month_conv,
        gap,
        alias,
    }
}

const fn b3(
    root: &'static str,
    name: &'static str,
    cls: &'static str,
    unit: &'static str,
    cur: &'static str,
    size: &'static str,
    alias: &'static [&'static str],
) -> Root {
    Root {
        root,
        src: Src::B3,
        cyc: ALL,
        yrs: 3,
        name,
        cls,
        ex: "B3",
        loc: "BR",
        unit,
        cur,
        size,
        tick: 0.0,
        roll: "",
        month_conv: false,
        gap: 4,
        alias,
    }
}

/// The catalogue roots (PersonalBB `commcatalog._SPECS`).
pub const ROOTS: &[Root] = &[
    y(
        "CL",
        "NYM",
        ALL,
        10,
        "US Crude WTI Future",
        "CRUDE",
        "NYMEX",
        "US",
        "USD/bbl",
        "USD",
        "1,000 bbl",
        0.01,
        "cl",
        false,
        2,
        &["WTI", "CL1", "OIL"],
    ),
    y(
        "BZ",
        "NYM",
        ALL,
        7,
        "European Crude Brent Future (NYMEX last day)",
        "CRUDE",
        "NYMEX",
        "SEA",
        "USD/bbl",
        "USD",
        "1,000 bbl",
        0.01,
        "bz",
        false,
        3,
        &["BRENT", "CO1", "CO"],
    ),
    ice(
        "B",
        "European Crude Brent Future (ICE)",
        "CRUDE",
        "ICEEU",
        "SEA",
        "USD/bbl",
        "USD",
        "1,000 bbl",
        0.01,
        "bz",
        false,
        3,
        &["ICEBRENT"],
    ),
    ice(
        "T",
        "US Crude WTI Future (ICE)",
        "CRUDE",
        "ICEEU",
        "US",
        "USD/bbl",
        "USD",
        "1,000 bbl",
        0.01,
        "cl",
        false,
        2,
        &["ICEWTI"],
    ),
    y(
        "RB",
        "NYM",
        ALL,
        4,
        "US Gasoline RBOB Future",
        "PRODUCTS",
        "NYMEX",
        "US",
        "USD/gal",
        "USD",
        "42,000 gal",
        0.0001,
        "mend",
        false,
        2,
        &["RBOB", "XB", "XB1"],
    ),
    y(
        "HO",
        "NYM",
        ALL,
        4,
        "US NY Harbor ULSD (Heating Oil) Future",
        "PRODUCTS",
        "NYMEX",
        "US",
        "USD/gal",
        "USD",
        "42,000 gal",
        0.0001,
        "mend",
        false,
        2,
        &["ULSD", "HO1"],
    ),
    ice(
        "G",
        "European Low Sulphur Gasoil Future",
        "PRODUCTS",
        "ICEEU",
        "NWE",
        "USD/t",
        "USD",
        "100 t",
        0.25,
        "gasoil",
        false,
        1,
        &["GASOIL", "QS", "QS1"],
    ),
    y(
        "NG",
        "NYM",
        ALL,
        10,
        "US Natural Gas Henry Hub Future",
        "GAS",
        "NYMEX",
        "US",
        "USD/MMBtu",
        "USD",
        "10,000 MMBtu",
        0.001,
        "ng",
        true,
        2,
        &["NG1", "HENRYHUB", "HH"],
    ),
    ice(
        "TTF",
        "Netherlands Natural Gas TTF Future",
        "GAS",
        "ICENDEX",
        "NL",
        "EUR/MWh",
        "EUR",
        "1 MW x h",
        0.005,
        "ttf",
        true,
        2,
        &["TTF1", "TFM"],
    ),
    ice(
        "EUA",
        "EU Carbon Allowance EUA Future",
        "CARBON",
        "ICENDEX",
        "EUU",
        "EUR/t CO2",
        "EUR",
        "1,000 t",
        0.01,
        "eua",
        false,
        12,
        &["CARBON", "MO1"],
    ),
    y(
        "GC",
        "CMX",
        ALL,
        4,
        "Gold Future",
        "PRECIOUS",
        "COMEX",
        "US",
        "USD/t oz",
        "USD",
        "100 t oz",
        0.1,
        "m3",
        false,
        2,
        &["GOLD", "GC1", "OURO"],
    ),
    y(
        "SI",
        "CMX",
        ALL,
        4,
        "Silver Future",
        "PRECIOUS",
        "COMEX",
        "US",
        "USD/t oz",
        "USD",
        "5,000 t oz",
        0.005,
        "m3",
        false,
        2,
        &["SILVER", "SI1", "PRATA"],
    ),
    y(
        "PL",
        "NYM",
        ALL,
        2,
        "Platinum Future",
        "PRECIOUS",
        "NYMEX",
        "US",
        "USD/t oz",
        "USD",
        "50 t oz",
        0.1,
        "m3",
        false,
        3,
        &["PLATINUM"],
    ),
    y(
        "PA",
        "NYM",
        ALL,
        2,
        "Palladium Future",
        "PRECIOUS",
        "NYMEX",
        "US",
        "USD/t oz",
        "USD",
        "100 t oz",
        0.5,
        "m3",
        false,
        3,
        &["PALLADIUM"],
    ),
    y(
        "HG",
        "CMX",
        ALL,
        3,
        "Copper USD/lb Future",
        "BASE",
        "COMEX",
        "US",
        "USD/lb",
        "USD",
        "25,000 lb",
        0.0005,
        "m3",
        false,
        2,
        &["COPPER", "HG1", "COBRE"],
    ),
    y(
        "ALI",
        "CMX",
        ALL,
        2,
        "Aluminum Future",
        "BASE",
        "COMEX",
        "US",
        "USD/t",
        "USD",
        "25 t",
        0.25,
        "m3",
        false,
        2,
        &["ALUMINUM"],
    ),
    y(
        "HRC",
        "CMX",
        ALL,
        2,
        "US Midwest Hot-Rolled Coil Steel (CRU) Future",
        "FERROUS",
        "COMEX",
        "US",
        "USD/short ton",
        "USD",
        "20 short tons",
        1.0,
        "mend",
        false,
        2,
        &["STEEL"],
    ),
    y(
        "ZC",
        "CBT",
        "HKNUZ",
        3,
        "Corn Future",
        "GRAINS",
        "CBOT",
        "US",
        "USc/bu",
        "USX",
        "5,000 bu",
        0.25,
        "cbot",
        false,
        4,
        &["CORN", "C1", "MILHO"],
    ),
    y(
        "ZW",
        "CBT",
        "HKNUZ",
        3,
        "Wheat SRW Future",
        "GRAINS",
        "CBOT",
        "US",
        "USc/bu",
        "USX",
        "5,000 bu",
        0.25,
        "cbot",
        false,
        4,
        &["WHEAT", "W1", "TRIGO"],
    ),
    y(
        "KE",
        "CBT",
        "HKNUZ",
        3,
        "Wheat HRW Future",
        "GRAINS",
        "CBOT",
        "US",
        "USc/bu",
        "USX",
        "5,000 bu",
        0.25,
        "cbot",
        false,
        4,
        &[],
    ),
    y(
        "ZO",
        "CBT",
        "HKNUZ",
        3,
        "Oat Future",
        "GRAINS",
        "CBOT",
        "US",
        "USc/bu",
        "USX",
        "5,000 bu",
        0.25,
        "cbot",
        false,
        4,
        &[],
    ),
    y(
        "ZR",
        "CBT",
        "FHKNUX",
        2,
        "Rough Rice Future",
        "GRAINS",
        "CBOT",
        "US",
        "USD/cwt",
        "USD",
        "2,000 cwt",
        0.005,
        "cbot",
        false,
        4,
        &[],
    ),
    y(
        "ZS",
        "CBT",
        "FHKNQUX",
        4,
        "Soybean Future",
        "OILSEEDS",
        "CBOT",
        "US",
        "USc/bu",
        "USX",
        "5,000 bu",
        0.25,
        "cbot",
        false,
        4,
        &["SOYBEANS", "S1", "SOJA"],
    ),
    y(
        "ZM",
        "CBT",
        "FHKNQUVZ",
        3,
        "Soybean Meal Future",
        "OILSEEDS",
        "CBOT",
        "US",
        "USD/short ton",
        "USD",
        "100 short tons",
        0.1,
        "cbot",
        false,
        4,
        &["MEAL"],
    ),
    y(
        "ZL",
        "CBT",
        "FHKNQUVZ",
        3,
        "Soybean Oil Future",
        "OILSEEDS",
        "CBOT",
        "US",
        "USc/lb",
        "USX",
        "60,000 lb",
        0.01,
        "cbot",
        false,
        4,
        &["SOYOIL"],
    ),
    y(
        "KC",
        "NYB",
        "HKNUZ",
        3,
        "Coffee C Arabica Future",
        "SOFTS",
        "ICEUS",
        "GL",
        "USc/lb",
        "USX",
        "37,500 lb",
        0.05,
        "m8",
        false,
        4,
        &["COFFEE", "KC1", "CAFE"],
    ),
    y(
        "SB",
        "NYB",
        "HKNV",
        3,
        "Sugar No. 11 Future",
        "SOFTS",
        "ICEUS",
        "GL",
        "USc/lb",
        "USX",
        "112,000 lb",
        0.01,
        "mend",
        false,
        6,
        &["SUGAR", "SB1"],
    ),
    y(
        "CC",
        "NYB",
        "HKNUZ",
        3,
        "Cocoa Future",
        "SOFTS",
        "ICEUS",
        "GL",
        "USD/t",
        "USD",
        "10 t",
        1.0,
        "m11",
        false,
        4,
        &["COCOA", "CC1", "CACAU"],
    ),
    y(
        "CT",
        "NYB",
        "HKNVZ",
        3,
        "Cotton No. 2 Future",
        "FIBER",
        "ICEUS",
        "GL",
        "USc/lb",
        "USX",
        "50,000 lb",
        0.01,
        "m17",
        false,
        5,
        &["COTTON", "CT1", "ALGODAO"],
    ),
    y(
        "OJ",
        "NYB",
        "FHKNUX",
        2,
        "FCOJ-A Orange Juice Future",
        "SOFTS",
        "ICEUS",
        "GL",
        "USc/lb",
        "USX",
        "15,000 lb",
        0.05,
        "m14",
        false,
        4,
        &["ORANGE"],
    ),
    y(
        "LE",
        "CME",
        "GJMQVZ",
        2,
        "Live Cattle Future",
        "LIVESTOCK",
        "CME",
        "US",
        "USc/lb",
        "USX",
        "40,000 lb",
        0.025,
        "mlast",
        false,
        3,
        &["CATTLE", "LC1"],
    ),
    y(
        "GF",
        "CME",
        "FHJKQUVX",
        2,
        "Feeder Cattle Future",
        "LIVESTOCK",
        "CME",
        "US",
        "USc/lb",
        "USX",
        "50,000 lb",
        0.025,
        "mlast",
        false,
        3,
        &["FEEDER"],
    ),
    y(
        "HE",
        "CME",
        "GJKMNQVZ",
        2,
        "Lean Hog Future",
        "LIVESTOCK",
        "CME",
        "US",
        "USc/lb",
        "USX",
        "40,000 lb",
        0.025,
        "b10",
        false,
        3,
        &["HOGS"],
    ),
    y(
        "DC",
        "CME",
        ALL,
        2,
        "Class III Milk Future",
        "DAIRY",
        "CME",
        "US",
        "USD/cwt",
        "USD",
        "200,000 lb",
        0.01,
        "mend",
        true,
        2,
        &["MILK"],
    ),
    y(
        "GDK",
        "CME",
        ALL,
        2,
        "Class IV Milk Future",
        "DAIRY",
        "CME",
        "US",
        "USD/cwt",
        "USD",
        "200,000 lb",
        0.01,
        "mend",
        true,
        2,
        &[],
    ),
    y(
        "CB",
        "CME",
        ALL,
        2,
        "Cash-Settled Butter Future",
        "DAIRY",
        "CME",
        "US",
        "USc/lb",
        "USX",
        "20,000 lb",
        0.025,
        "mend",
        true,
        2,
        &[],
    ),
    y(
        "CSC",
        "CME",
        ALL,
        2,
        "Cash-Settled Cheese Future",
        "DAIRY",
        "CME",
        "US",
        "USD/lb",
        "USD",
        "20,000 lb",
        0.001,
        "mend",
        true,
        2,
        &[],
    ),
    y(
        "GNF",
        "CME",
        ALL,
        2,
        "Nonfat Dry Milk Future",
        "DAIRY",
        "CME",
        "US",
        "USc/lb",
        "USX",
        "44,000 lb",
        0.025,
        "mend",
        true,
        2,
        &[],
    ),
    y(
        "LBR",
        "CME",
        "FHKNUX",
        2,
        "Lumber Future",
        "FOREST",
        "CME",
        "US",
        "USD/mbf",
        "USD",
        "27,500 board ft",
        0.5,
        "cbot",
        false,
        4,
        &["LUMBER"],
    ),
    b3(
        "BGI",
        "B3 Live Cattle Future",
        "LIVESTOCK",
        "BRL/@ (15 kg)",
        "BRL",
        "330 @",
        &["BOI"],
    ),
    b3(
        "CCM",
        "B3 Corn Future",
        "GRAINS",
        "BRL/60 kg",
        "BRL",
        "450 x 60 kg",
        &[],
    ),
    b3(
        "SJC",
        "B3 Soybean (CME mini) Future",
        "OILSEEDS",
        "USD/60 kg",
        "USD",
        "450 x 60 kg",
        &[],
    ),
    b3(
        "SOY",
        "Santos FOB Soybean Future",
        "OILSEEDS",
        "USD/t",
        "USD",
        "136 t",
        &[],
    ),
    b3(
        "ICF",
        "B3 Arabica Coffee 4/5 Future",
        "SOFTS",
        "USD/60 kg",
        "USD",
        "100 x 60 kg",
        &[],
    ),
    b3(
        "CNL",
        "B3 Conilon Coffee Future",
        "SOFTS",
        "BRL/60 kg",
        "BRL",
        "100 x 60 kg",
        &[],
    ),
    b3(
        "ETH",
        "B3 Hydrous Ethanol Future",
        "BIOFUEL",
        "BRL/m3",
        "BRL",
        "30 m3",
        &[],
    ),
];

/// B3 financial roots `CT` also tables (PersonalBB sent them to FUT).
pub const B3_FINANCIAL: &[Root] = &[
    b3(
        "DI1",
        "One-Day Interbank Deposit (DI)",
        "RATES",
        "% p.a.",
        "BRL",
        "R$ 100,000 at expiry",
        &["DI"],
    ),
    b3(
        "DOL",
        "B3 US Dollar Future",
        "FX",
        "BRL/1,000 USD",
        "BRL",
        "50,000 USD",
        &["USDBRL", "DOLAR"],
    ),
    b3(
        "WDO",
        "B3 Mini US Dollar Future",
        "FX",
        "BRL/1,000 USD",
        "BRL",
        "10,000 USD",
        &[],
    ),
    b3(
        "IND",
        "B3 Ibovespa Future",
        "INDEX",
        "points",
        "BRL",
        "R$ 1 x points",
        &["IBOV"],
    ),
    b3(
        "WIN",
        "B3 Mini Ibovespa Future",
        "INDEX",
        "points",
        "BRL",
        "R$ 0.20 x points",
        &[],
    ),
    b3(
        "DDI",
        "B3 FX Coupon (DDI)",
        "RATES",
        "% p.a.",
        "BRL",
        "USD 50,000",
        &[],
    ),
    b3(
        "DAP",
        "B3 IPCA Coupon (DAP)",
        "RATES",
        "% p.a.",
        "BRL",
        "R$ 0.00025 x points",
        &[],
    ),
];

/// Commodity indices quoted on Yahoo: `(symbol, name, unit)`.
const INDICES: [(&str, &str, &str); 3] = [
    ("^SPGSCI", "S&P GSCI Index", "pts"),
    ("GD=F", "S&P GSCI Index Future", "pts"),
    ("AW=F", "Bloomberg Commodity Index Future", "pts"),
];

/// One computed spread: `(id, name, class, kind, unit, loc, cycle, legs (root, weight, month offset), ratio)`.
type SpreadSpec = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, f64, i32)],
    bool,
);

/// The spreads computed from real legs (PersonalBB `SPREAD_SPECS`).
pub const SPREADS: &[SpreadSpec] = &[
    (
        "CRACK321",
        "321 WTI:RBOB:HO Future Crack Spread",
        "CRUDE",
        "PRODUCT",
        "USD/bbl",
        "US",
        ALL,
        &[
            ("RB", 2.0 * GAL / 3.0, 0),
            ("HO", GAL / 3.0, 0),
            ("CL", -1.0, 0),
        ],
        false,
    ),
    (
        "RBCRACK",
        "US Gasoline RBOB vs WTI Crack",
        "PRODUCTS",
        "PRODUCT",
        "USD/bbl",
        "US",
        ALL,
        &[("RB", GAL, 0), ("CL", -1.0, 0)],
        false,
    ),
    (
        "HOCRACK",
        "US ULSD (Heating Oil) vs WTI Crack",
        "PRODUCTS",
        "PRODUCT",
        "USD/bbl",
        "US",
        ALL,
        &[("HO", GAL, 0), ("CL", -1.0, 0)],
        false,
    ),
    (
        "RBBRENT",
        "US Gasoline RBOB vs Brent Crack",
        "PRODUCTS",
        "PRODUCT",
        "USD/bbl",
        "US",
        ALL,
        &[("RB", GAL, 0), ("BZ", -1.0, 0)],
        false,
    ),
    (
        "HOBRENT",
        "US ULSD (Heating Oil) vs Brent Crack",
        "PRODUCTS",
        "PRODUCT",
        "USD/bbl",
        "US",
        ALL,
        &[("HO", GAL, 0), ("BZ", -1.0, 0)],
        false,
    ),
    (
        "RBHO",
        "US Gasoline RBOB vs ULSD",
        "PRODUCTS",
        "PRODUCT",
        "USc/gal",
        "US",
        ALL,
        &[("RB", 100.0, 0), ("HO", -100.0, 0)],
        false,
    ),
    (
        "HOGO",
        "US ULSD vs European Gasoil (HOGO)",
        "PRODUCTS",
        "LOCATION",
        "USc/gal",
        "US",
        ALL,
        &[("HO", 100.0, 0), ("G", -100.0 / (BBL_T_GASOIL * GAL), 0)],
        false,
    ),
    (
        "BRENTWTI",
        "European Brent vs US WTI",
        "CRUDE",
        "LOCATION",
        "USD/bbl",
        "SEA",
        ALL,
        &[("BZ", 1.0, 0), ("CL", -1.0, 0)],
        false,
    ),
    (
        "ARBB",
        "ICE Brent vs ICE WTI",
        "CRUDE",
        "LOCATION",
        "USD/bbl",
        "SEA",
        ALL,
        &[("B", 1.0, 0), ("T", -1.0, 0)],
        false,
    ),
    (
        "GOCRACK",
        "European Gasoil vs Brent Crack",
        "PRODUCTS",
        "PRODUCT",
        "USD/bbl",
        "NWE",
        ALL,
        &[("G", 1.0 / BBL_T_GASOIL, 0), ("B", -1.0, 0)],
        false,
    ),
    (
        "CALCL",
        "US Crude WTI Calendar Spread",
        "CRUDE",
        "CALENDAR",
        "USD/bbl",
        "US",
        ALL,
        &[("CL", 1.0, 0), ("CL", -1.0, 1)],
        false,
    ),
    (
        "CALBZ",
        "European Brent Calendar Spread",
        "CRUDE",
        "CALENDAR",
        "USD/bbl",
        "SEA",
        ALL,
        &[("BZ", 1.0, 0), ("BZ", -1.0, 1)],
        false,
    ),
    (
        "CALHO",
        "US ULSD Calendar Spread",
        "PRODUCTS",
        "CALENDAR",
        "USD/gal",
        "US",
        ALL,
        &[("HO", 1.0, 0), ("HO", -1.0, 1)],
        false,
    ),
    (
        "CALRB",
        "US Gasoline RBOB Calendar Spread",
        "PRODUCTS",
        "CALENDAR",
        "USD/gal",
        "US",
        ALL,
        &[("RB", 1.0, 0), ("RB", -1.0, 1)],
        false,
    ),
    (
        "CALNG",
        "US Natural Gas Henry Hub Calendar Spread",
        "GAS",
        "CALENDAR",
        "USD/MMBtu",
        "US",
        ALL,
        &[("NG", 1.0, 0), ("NG", -1.0, 1)],
        false,
    ),
    (
        "NGHJ",
        "US Natural Gas Henry Hub Mar-Apr Spread",
        "GAS",
        "CALENDAR",
        "USD/MMBtu",
        "US",
        "H",
        &[("NG", 1.0, 0), ("NG", -1.0, 1)],
        false,
    ),
    (
        "CRUSH",
        "Soybean Board Crush",
        "OILSEEDS",
        "PRODUCT",
        "USc/bu",
        "US",
        "FHKNQ",
        &[("ZM", 2.2, 0), ("ZL", 11.0, 0), ("ZS", -1.0, 0)],
        false,
    ),
    (
        "WHCORN",
        "Wheat SRW vs Corn",
        "GRAINS",
        "PRODUCT",
        "USc/bu",
        "US",
        "HKNUZ",
        &[("ZW", 1.0, 0), ("ZC", -1.0, 0)],
        false,
    ),
    (
        "KWW",
        "Wheat HRW vs SRW",
        "GRAINS",
        "PRODUCT",
        "USc/bu",
        "US",
        "HKNUZ",
        &[("KE", 1.0, 0), ("ZW", -1.0, 0)],
        false,
    ),
    (
        "SOYCORN",
        "Soybean / Corn Ratio",
        "OILSEEDS",
        "RATIO",
        "x",
        "US",
        "HKNU",
        &[("ZS", 1.0, 0), ("ZC", 1.0, 0)],
        true,
    ),
    (
        "GOLDSILVER",
        "Gold / Silver Ratio",
        "PRECIOUS",
        "RATIO",
        "x",
        "US",
        "GJMQVZHKNU",
        &[("GC", 1.0, 0), ("SI", 1.0, 0)],
        true,
    ),
    (
        "PLGC",
        "Platinum vs Gold",
        "PRECIOUS",
        "PRODUCT",
        "USD/t oz",
        "US",
        "FJNV",
        &[("PL", 1.0, 0), ("GC", -1.0, 0)],
        false,
    ),
    (
        "CALHG",
        "Copper Calendar Spread",
        "BASE",
        "CALENDAR",
        "USD/lb",
        "US",
        "HKNUZ",
        &[("HG", 1.0, 0), ("HG", -1.0, 1)],
        false,
    ),
];

/// One CFVL column: `(id, label, unit, currency, decimals, legs (root, weight, in EUR), ratio)`.
type FvCol = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    u8,
    &'static [(&'static str, f64, bool)],
    bool,
);

/// The CFVL families (PersonalBB `commcurve.FAMILIES`).
pub const FAMILIES: &[(&str, &str, &[FvCol])] = &[
    (
        "OIL",
        "Crude & Products",
        &[
            (
                "WTI",
                "WTI",
                "USD/bbl",
                Some("USD"),
                2,
                &[("CL", 1.0, false)],
                false,
            ),
            (
                "BRENT",
                "Brent",
                "USD/bbl",
                Some("USD"),
                2,
                &[("BZ", 1.0, false)],
                false,
            ),
            (
                "BRENT-WTI",
                "Brent-WTI",
                "USD/bbl",
                Some("USD"),
                2,
                &[("BZ", 1.0, false), ("CL", -1.0, false)],
                false,
            ),
            (
                "HO",
                "HO",
                "USc/gal",
                Some("USX"),
                2,
                &[("HO", 100.0, false)],
                false,
            ),
            (
                "HO-WTI",
                "HO-WTI",
                "USD/bbl",
                Some("USD"),
                2,
                &[("HO", GAL, false), ("CL", -1.0, false)],
                false,
            ),
            (
                "HO-BRENT",
                "HO-Brent",
                "USD/bbl",
                Some("USD"),
                2,
                &[("HO", GAL, false), ("BZ", -1.0, false)],
                false,
            ),
            (
                "RBOB",
                "RBOB",
                "USc/gal",
                Some("USX"),
                2,
                &[("RB", 100.0, false)],
                false,
            ),
            (
                "RBOB-WTI",
                "RBOB-WTI",
                "USD/bbl",
                Some("USD"),
                2,
                &[("RB", GAL, false), ("CL", -1.0, false)],
                false,
            ),
            (
                "RBOB-BRENT",
                "RBOB-Brent",
                "USD/bbl",
                Some("USD"),
                2,
                &[("RB", GAL, false), ("BZ", -1.0, false)],
                false,
            ),
            (
                "RBOB-HO",
                "RBOB-HO",
                "USc/gal",
                Some("USX"),
                2,
                &[("RB", 100.0, false), ("HO", -100.0, false)],
                false,
            ),
            (
                "GASOIL",
                "Gasoil",
                "USD/t",
                Some("USD"),
                2,
                &[("G", 1.0, false)],
                false,
            ),
            (
                "HOGO",
                "HOGO",
                "USc/gal",
                Some("USX"),
                2,
                &[
                    ("HO", 100.0, false),
                    ("G", -100.0 / (BBL_T_GASOIL * GAL), false),
                ],
                false,
            ),
            (
                "CRACK321",
                "3-2-1",
                "USD/bbl",
                Some("USD"),
                2,
                &[
                    ("RB", 2.0 * GAL / 3.0, false),
                    ("HO", GAL / 3.0, false),
                    ("CL", -1.0, false),
                ],
                false,
            ),
            (
                "GO-BRENT",
                "Gasoil-Brent",
                "USD/bbl",
                Some("USD"),
                2,
                &[("G", 1.0 / BBL_T_GASOIL, false), ("BZ", -1.0, false)],
                false,
            ),
        ],
    ),
    (
        "GAS",
        "Natural Gas",
        &[
            (
                "HH",
                "Henry Hub",
                "USD/MMBtu",
                Some("USD"),
                3,
                &[("NG", 1.0, false)],
                false,
            ),
            (
                "TTF",
                "TTF",
                "EUR/MWh",
                Some("EUR"),
                3,
                &[("TTF", 1.0, false)],
                false,
            ),
            (
                "TTF-USD",
                "TTF US$",
                "USD/MMBtu",
                Some("USD"),
                3,
                &[("TTF", 1.0 / MWH_MMBTU, true)],
                false,
            ),
            (
                "TTF-HH",
                "TTF-HH",
                "USD/MMBtu",
                Some("USD"),
                3,
                &[("TTF", 1.0 / MWH_MMBTU, true), ("NG", -1.0, false)],
                false,
            ),
            (
                "EUA",
                "EUA",
                "EUR/t CO2",
                Some("EUR"),
                2,
                &[("EUA", 1.0, false)],
                false,
            ),
        ],
    ),
    (
        "METALS",
        "Metals",
        &[
            (
                "GOLD",
                "Gold",
                "USD/t oz",
                Some("USD"),
                1,
                &[("GC", 1.0, false)],
                false,
            ),
            (
                "SILVER",
                "Silver",
                "USD/t oz",
                Some("USD"),
                3,
                &[("SI", 1.0, false)],
                false,
            ),
            (
                "AU/AG",
                "Au/Ag",
                "x",
                None,
                2,
                &[("GC", 1.0, false), ("SI", 1.0, false)],
                true,
            ),
            (
                "PLAT",
                "Platinum",
                "USD/t oz",
                Some("USD"),
                1,
                &[("PL", 1.0, false)],
                false,
            ),
            (
                "PALL",
                "Palladium",
                "USD/t oz",
                Some("USD"),
                1,
                &[("PA", 1.0, false)],
                false,
            ),
            (
                "COPPER",
                "Copper",
                "USc/lb",
                Some("USX"),
                2,
                &[("HG", 100.0, false)],
                false,
            ),
            (
                "ALUM",
                "Aluminum",
                "USD/t",
                Some("USD"),
                1,
                &[("ALI", 1.0, false)],
                false,
            ),
            (
                "HRC",
                "HRC",
                "USD/st",
                Some("USD"),
                0,
                &[("HRC", 1.0, false)],
                false,
            ),
        ],
    ),
    (
        "GRAINS",
        "Grains & Oilseeds",
        &[
            (
                "CORN",
                "Corn",
                "USc/bu",
                Some("USX"),
                2,
                &[("ZC", 1.0, false)],
                false,
            ),
            (
                "WHEAT",
                "Wheat SRW",
                "USc/bu",
                Some("USX"),
                2,
                &[("ZW", 1.0, false)],
                false,
            ),
            (
                "HRW",
                "Wheat HRW",
                "USc/bu",
                Some("USX"),
                2,
                &[("KE", 1.0, false)],
                false,
            ),
            (
                "HRW-SRW",
                "HRW-SRW",
                "USc/bu",
                Some("USX"),
                2,
                &[("KE", 1.0, false), ("ZW", -1.0, false)],
                false,
            ),
            (
                "WHEAT-CORN",
                "Wheat-Corn",
                "USc/bu",
                Some("USX"),
                2,
                &[("ZW", 1.0, false), ("ZC", -1.0, false)],
                false,
            ),
            (
                "SOY",
                "Soybeans",
                "USc/bu",
                Some("USX"),
                2,
                &[("ZS", 1.0, false)],
                false,
            ),
            (
                "MEAL",
                "Meal",
                "USD/st",
                Some("USD"),
                1,
                &[("ZM", 1.0, false)],
                false,
            ),
            (
                "SOYOIL",
                "Soy oil",
                "USc/lb",
                Some("USX"),
                2,
                &[("ZL", 1.0, false)],
                false,
            ),
            (
                "CRUSH",
                "Crush",
                "USc/bu",
                Some("USX"),
                2,
                &[("ZM", 2.2, false), ("ZL", 11.0, false), ("ZS", -1.0, false)],
                false,
            ),
            (
                "SOY/CORN",
                "Soy/Corn",
                "x",
                None,
                3,
                &[("ZS", 1.0, false), ("ZC", 1.0, false)],
                true,
            ),
        ],
    ),
    (
        "SOFTS",
        "Softs",
        &[
            (
                "COFFEE",
                "Coffee",
                "USc/lb",
                Some("USX"),
                2,
                &[("KC", 1.0, false)],
                false,
            ),
            (
                "SUGAR",
                "Sugar 11",
                "USc/lb",
                Some("USX"),
                2,
                &[("SB", 1.0, false)],
                false,
            ),
            (
                "COCOA",
                "Cocoa",
                "USD/t",
                Some("USD"),
                0,
                &[("CC", 1.0, false)],
                false,
            ),
            (
                "COTTON",
                "Cotton",
                "USc/lb",
                Some("USX"),
                2,
                &[("CT", 1.0, false)],
                false,
            ),
            (
                "OJ",
                "OJ",
                "USc/lb",
                Some("USX"),
                2,
                &[("OJ", 1.0, false)],
                false,
            ),
        ],
    ),
    (
        "LIVESTOCK",
        "Livestock & Dairy",
        &[
            (
                "CATTLE",
                "Live cattle",
                "USc/lb",
                Some("USX"),
                3,
                &[("LE", 1.0, false)],
                false,
            ),
            (
                "FEEDER",
                "Feeder",
                "USc/lb",
                Some("USX"),
                3,
                &[("GF", 1.0, false)],
                false,
            ),
            (
                "FC-LC",
                "Feeder-Live",
                "USc/lb",
                Some("USX"),
                3,
                &[("GF", 1.0, false), ("LE", -1.0, false)],
                false,
            ),
            (
                "HOGS",
                "Lean hogs",
                "USc/lb",
                Some("USX"),
                3,
                &[("HE", 1.0, false)],
                false,
            ),
            (
                "MILK3",
                "Milk III",
                "USD/cwt",
                Some("USD"),
                2,
                &[("DC", 1.0, false)],
                false,
            ),
            (
                "MILK4",
                "Milk IV",
                "USD/cwt",
                Some("USD"),
                2,
                &[("GDK", 1.0, false)],
                false,
            ),
            (
                "BUTTER",
                "Butter",
                "USc/lb",
                Some("USX"),
                2,
                &[("CB", 1.0, false)],
                false,
            ),
            (
                "CHEESE",
                "Cheese",
                "USD/lb",
                Some("USD"),
                3,
                &[("CSC", 1.0, false)],
                false,
            ),
        ],
    ),
    (
        "B3",
        "B3 Agriculture",
        &[
            (
                "BGI",
                "Live cattle",
                "BRL/@",
                Some("BRL"),
                2,
                &[("BGI", 1.0, false)],
                false,
            ),
            (
                "CCM",
                "Corn",
                "BRL/60 kg",
                Some("BRL"),
                2,
                &[("CCM", 1.0, false)],
                false,
            ),
            (
                "SJC",
                "Soybeans",
                "USD/60 kg",
                Some("USD"),
                2,
                &[("SJC", 1.0, false)],
                false,
            ),
            (
                "ICF",
                "Coffee 4/5",
                "USD/60 kg",
                Some("USD"),
                2,
                &[("ICF", 1.0, false)],
                false,
            ),
            (
                "CNL",
                "Conilon",
                "BRL/60 kg",
                Some("BRL"),
                2,
                &[("CNL", 1.0, false)],
                false,
            ),
            (
                "ETH",
                "Ethanol",
                "BRL/m3",
                Some("BRL"),
                2,
                &[("ETH", 1.0, false)],
                false,
            ),
        ],
    ),
];

/// The root behind what a user may type (`CL`, `WTI`, `CL=F`, `CLF27.NYM`, `DI1F27`).
#[must_use]
pub fn root_of(raw: &str) -> Option<&'static Root> {
    let mut s = raw.trim().to_ascii_uppercase();
    for end in [" COMDTY", " CMDTY", ".YF", ".CMD", "=F", "_F"] {
        if let Some(x) = s.strip_suffix(end) {
            s = x.to_owned();
        }
    }
    for sfx in [".NYM", ".CMX", ".CBT", ".NYB", ".CME"] {
        if let Some(x) = s.strip_suffix(sfx) {
            s = x.to_owned();
        }
    }
    let all = || ROOTS.iter().chain(B3_FINANCIAL.iter());
    if let Some(r) = all().find(|r| r.root == s || r.alias.contains(&s.as_str())) {
        return Some(r);
    }
    // A month contract: root + month letter + two-digit year.
    let b = s.as_bytes();
    if b.len() >= 4
        && b[b.len() - 2..].iter().all(u8::is_ascii_digit)
        && ALL.as_bytes().contains(&b[b.len() - 3])
    {
        let head = &s[..s.len() - 3];
        return all().find(|r| r.root == head);
    }
    None
}

fn is_bd(d: Date) -> bool {
    !matches!(d.weekday(), Weekday::Saturday | Weekday::Sunday)
        && !matches!((d.month(), d.day()), (1, 1) | (12, 25))
}

/// `n` business days before `d`.
fn back(mut d: Date, mut n: i32) -> Date {
    while n > 0 {
        d = d.yesterday().unwrap_or(d);
        if is_bd(d) {
            n -= 1;
        }
    }
    d
}

fn ym(y: i16, m: i8, k: i32) -> (i16, i8) {
    let i = i32::from(y) * 12 + i32::from(m) - 1 + k;
    (
        i16::try_from(i.div_euclid(12)).unwrap_or(y),
        i8::try_from(i.rem_euclid(12) + 1).unwrap_or(m),
    )
}

fn first_of((y, m): (i16, i8)) -> Date {
    Date::new(y, m, 1).unwrap_or(Date::MIN)
}

/// The last trading day of a month contract by the exchange rule (weekday calendar).
#[must_use]
pub fn rule_expiry(rule: &str, (y, m): (i16, i8)) -> Date {
    let first = first_of((y, m));
    let next = first_of(ym(y, m, 1));
    let prev = first_of(ym(y, m, -1));
    let on = |d: i8, base: Date| Date::new(base.year(), base.month(), d).unwrap_or(base);
    match rule {
        "cl" => {
            let mut d = on(25, prev);
            while !is_bd(d) {
                d = d.yesterday().unwrap_or(d);
            }
            back(d, 3)
        }
        "bz" => back(prev, 1),
        "mend" => back(first, 1),
        "ng" => back(first, 3),
        "ttf" => back(first, 2),
        "gasoil" => back(on(14, first), 2),
        "eua" => {
            let mut d = back(next, 1);
            while d.weekday() != Weekday::Monday {
                d = d.yesterday().unwrap_or(d);
            }
            d
        }
        "cbot" | "b10" => back(on(15, first), 1),
        "m3" => back(next, 3),
        "m8" => back(next, 8),
        "m11" => back(next, 11),
        "m14" => back(next, 14),
        "m17" => back(next, 17),
        _ => back(next, 1),
    }
}

/// The Yahoo symbol of a month contract (`CLF27.NYM`).
#[must_use]
pub fn yahoo_symbol(root: &str, sfx: &str, (y, m): (i16, i8)) -> String {
    let letter = ALL.as_bytes()[usize::try_from(m - 1).unwrap_or(0)] as char;
    format!("{root}{letter}{:02}.{sfx}", y.rem_euclid(100))
}

/// `(year, month)` of a B3 code's month letter and year (`CCMF27` → 2027-01).
fn b3_month(symbol: &str) -> Option<(i16, i8)> {
    let b = symbol.as_bytes();
    if b.len() < 4 {
        return None;
    }
    let m = ALL.as_bytes().iter().position(|c| *c == b[b.len() - 3])?;
    let yy: i16 = symbol[symbol.len() - 2..].parse().ok()?;
    Some((2000 + yy, i8::try_from(m + 1).ok()?))
}

/// One month contract of a strip.
#[derive(Debug, Clone)]
pub struct Contract {
    pub symbol: String,
    pub month: (i16, i8),
    pub expiry: Date,
    /// The expiry comes from the exchange rule (not the source).
    pub expiry_rule: bool,
    pub value: Option<f64>,
    pub prev: Option<f64>,
    pub chg_pct: Option<f64>,
    /// `true` = settlement, `false` = last trade of the running session.
    pub settle: bool,
    pub date: Option<Date>,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub volume: Option<f64>,
    pub oi: Option<f64>,
}

/// The listed month contracts of a root.
#[derive(Debug, Clone, Default)]
pub struct Strip {
    pub rows: Vec<Contract>,
}

/// One Yahoo quote: `(last, prev, session date, name)`.
pub type Quote = (f64, Option<f64>, Option<Date>, Option<String>);
/// A `(year, month)` contract month.
type Month = (i16, i8);
/// A spread leg: `(root, weight, month, Yahoo symbol | None)`.
type SpreadLeg = (&'static str, f64, Month, Option<String>);
/// A CFVL column: values, previous values, reference contracts.
type MatrixCol = (Vec<Option<f64>>, Vec<Option<f64>>, Vec<Option<String>>);
/// A pricing point: `(date, month, contract, value, prev)`.
type PricePoint = (Date, Month, String, f64, Option<f64>);

/// The Yahoo quotes of the COMM board (`symbol → (last, prev, session date, name)`).
#[derive(Debug, Clone, Default)]
pub struct CommQuotes {
    pub q: HashMap<String, Quote>,
}

fn month_code((y, m): (i16, i8)) -> String {
    format!("{y:04}-{m:02}")
}

/// The first listed month of `cyc` whose first day is `skip` days away or more.
fn next_month(cyc: &str, today: Date, skip: i32) -> (i16, i8) {
    for k in 0..26 {
        let (y, m) = ym(today.year(), today.month(), k);
        let letter = ALL.as_bytes()[usize::try_from(m - 1).unwrap_or(0)];
        let away = today
            .until(first_of((y, m)))
            .map(|s| s.get_days())
            .unwrap_or(0);
        if cyc.as_bytes().contains(&letter) && away >= skip {
            return (y, m);
        }
    }
    (today.year(), today.month())
}

fn spec(root: &str) -> Option<&'static Root> {
    ROOTS
        .iter()
        .chain(B3_FINANCIAL.iter())
        .find(|r| r.root == root)
}

/// The legs of a spread: `(root, weight, month, Yahoo symbol | None)`.
fn spread_legs(s: &SpreadSpec, today: Date) -> (Month, Vec<SpreadLeg>) {
    let skip = if s.7.iter().any(|(r, ..)| *r == "BZ" || *r == "B") {
        45
    } else {
        20
    };
    let month = next_month(s.6, today, skip);
    let legs =
        s.7.iter()
            .map(|(root, k, off)| {
                let mut mm = month;
                if *off != 0 {
                    mm = ym(month.0, month.1, 1);
                    let in_cycle = |mm: (i16, i8)| {
                        s.6.as_bytes()
                            .contains(&ALL.as_bytes()[usize::try_from(mm.1 - 1).unwrap_or(0)])
                    };
                    while s.6 != "H" && !in_cycle(mm) {
                        mm = ym(mm.0, mm.1, 1);
                    }
                }
                let sym = match spec(root).map(|r| r.src) {
                    Some(Src::Yahoo(sfx)) => Some(yahoo_symbol(root, sfx, mm)),
                    _ => None,
                };
                (*root, *k, mm, sym)
            })
            .collect();
    (month, legs)
}

fn combine(ratio: bool, vals: &[(f64, f64)]) -> Option<f64> {
    if ratio {
        let (a, b) = (vals.first()?.0, vals.get(1)?.0);
        (b != 0.0).then(|| a / b)
    } else {
        Some(vals.iter().map(|(v, k)| v * k).sum())
    }
}

/// Up to 50 symbols per Yahoo batch.
pub(crate) async fn yahoo_batch(
    y: &sentinel_providers::personal::yahoo::Yahoo,
    symbols: &[String],
) -> Result<CommQuotes, &'static str> {
    let mut out = CommQuotes::default();
    let mut failed = None;
    for chunk in symbols.chunks(MAX_QUOTE_BATCH) {
        let list: Vec<&str> = chunk.iter().map(String::as_str).collect();
        match y.fetch_quote_batch(&list).await {
            Ok(rows) => {
                for q in rows {
                    out.q.insert(
                        q.symbol.to_ascii_uppercase(),
                        (q.price, q.prev_close, q.session_date, q.name),
                    );
                }
            }
            Err(e) => failed = Some(provider_error_code(&e)),
        }
    }
    match failed {
        Some(code) if out.q.is_empty() => Err(code),
        _ => Ok(out),
    }
}

/// The source label of a root.
fn provider_of(r: &Root) -> &'static str {
    match r.src {
        Src::Yahoo(_) => YAHOO,
        Src::B3 => BRAPI,
        Src::Ice => "ice",
    }
}

impl BoardService {
    /// The strip of a root, from the cache (spawning its fetch when due). `Err` holds the
    /// unavailable source block.
    async fn strip(
        self: &Arc<Self>,
        r: &'static Root,
        as_of: Timestamp,
    ) -> (
        sentinel_core::shp1::MonitorSourceDto,
        bool,
        Option<Arc<Strip>>,
    ) {
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        let snap = match r.src {
            Src::Ice => return (unavailable("ice", false, "NOT_COVERED"), false, None),
            Src::Yahoo(sfx) => {
                let Some(yahoo) = self.src.yahoo.clone() else {
                    return (missing(YAHOO, true), false, None);
                };
                self.quotes
                    .get(&format!("y:{}", r.root), move || async move {
                        let mut months = Vec::new();
                        for k in -1..=(r.yrs * 12 + 1) {
                            let mm = ym(today.year(), today.month(), k);
                            let letter = ALL.as_bytes()[usize::try_from(mm.1 - 1).unwrap_or(0)];
                            if r.cyc.as_bytes().contains(&letter) {
                                months.push(mm);
                            }
                        }
                        let symbols: Vec<String> = months
                            .iter()
                            .map(|mm| yahoo_symbol(r.root, sfx, *mm))
                            .collect();
                        let q = yahoo_batch(&yahoo, &symbols).await?;
                        let session = q.q.values().filter_map(|x| x.2).max();
                        let rows = months
                            .iter()
                            .zip(&symbols)
                            .filter_map(|(mm, sym)| {
                                let (last, prev, date, _) = q.q.get(sym)?.clone();
                                let expiry = rule_expiry(r.roll, *mm);
                                (expiry >= today).then(|| Contract {
                                    symbol: sym.clone(),
                                    month: *mm,
                                    expiry,
                                    expiry_rule: true,
                                    value: Some(last),
                                    prev,
                                    chg_pct: prev
                                        .filter(|p| *p != 0.0)
                                        .map(|p| (last / p - 1.0) * 100.0),
                                    settle: date.is_some() && date < session,
                                    date,
                                    open: None,
                                    high: None,
                                    low: None,
                                    volume: None,
                                    oi: None,
                                })
                            })
                            .collect();
                        Ok(Strip { rows })
                    })
                    .await
            }
            Src::B3 => {
                let client = match self.brapi().await {
                    Ok(c) => c,
                    Err(code) => return (unavailable(BRAPI, false, code), false, None),
                };
                self.quotes
                    .get(&format!("b3:{}", r.root), move || async move {
                        let list = client
                            .term_structure(r.root)
                            .await
                            .map_err(|e| provider_error_code(&e))?;
                        let mut rows: Vec<Contract> = list
                            .into_iter()
                            .filter_map(|c| {
                                let month = b3_month(&c.symbol)?;
                                let rate = c.quotation.as_deref() == Some("rate");
                                let value = if rate {
                                    c.settlement_rate
                                } else {
                                    c.settlement.or(c.close)
                                };
                                let expiry = c.expiration.or(c.last_trade)?;
                                let prev = if rate {
                                    None
                                } else {
                                    value.zip(c.change_pct).map(|(v, p)| v / (1.0 + p / 100.0))
                                };
                                (expiry >= today).then_some(Contract {
                                    symbol: c.symbol,
                                    month,
                                    expiry,
                                    expiry_rule: false,
                                    value,
                                    prev,
                                    chg_pct: c.change_pct,
                                    settle: true,
                                    date: c.session,
                                    open: c.open,
                                    high: c.high,
                                    low: c.low,
                                    volume: c.volume,
                                    oi: c.open_interest,
                                })
                            })
                            .collect();
                        rows.sort_by_key(|c| (c.expiry, c.month));
                        Ok(Strip { rows })
                    })
                    .await
            }
        };
        let pu = matches!(r.src, Src::Yahoo(_));
        let source = source_of(&snap, as_of, provider_of(r), pu);
        (
            source,
            snap.refreshing,
            snap.visible(as_of).map(|(s, _)| Arc::new(s.clone())),
        )
    }

    pub(crate) async fn ct_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = if req.key == "*" {
            "CL"
        } else {
            req.key.as_str()
        };
        let r: &'static Root = root_of(key).ok_or((INVALID_ARGUMENT, "unknown futures root"))?;
        let mut resp =
            BoardResp::empty(req, missing(provider_of(r), matches!(r.src, Src::Yahoo(_))));
        let (source, refreshing, strip) = self.strip(r, as_of).await;
        resp.source = source;
        resp.refreshing = refreshing;
        resp.notes.insert("root".into(), r.root.to_owned());
        resp.notes.insert("name".into(), r.name.to_owned());
        resp.notes.insert("exchange".into(), r.ex.to_owned());
        resp.notes.insert("unit".into(), r.unit.to_owned());
        if !r.size.is_empty() {
            resp.notes.insert("size".into(), r.size.to_owned());
        }
        if r.tick > 0.0 {
            resp.notes.insert("tick".into(), r.tick.to_string());
        }
        if r.src == Src::Ice {
            resp.notes.insert(
                "why".into(),
                "ICE publishes no free month-contract feed Sentinel can use".into(),
            );
        }
        let Some(strip) = strip else {
            return Ok(resp);
        };
        let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let fresh = |c: &Contract| {
            c.date
                .is_some_and(|d| d >= today.checked_sub(FRESH_DAYS.days()).unwrap_or(today))
        };
        let rows: Vec<&Contract> = strip.rows.iter().filter(|c| c.value.is_some()).collect();
        let front = rows.iter().find(|c| fresh(c)).and_then(|c| c.value);
        let vol: f64 = rows.iter().filter_map(|c| c.volume).sum();
        let oi: f64 = rows.iter().filter_map(|c| c.oi).sum();
        resp.notes
            .insert("contracts".into(), rows.len().to_string());
        resp.notes.insert("volume".into(), fmt_num(Some(vol), 0));
        if oi > 0.0 {
            resp.notes
                .insert("open_interest".into(), fmt_num(Some(oi), 0));
        }
        // Slope: last fresh point within 12 months against the front.
        let curve: Vec<&&Contract> = rows.iter().filter(|c| fresh(c)).collect();
        if let (Some(a), Some(b)) = (
            curve.first(),
            curve.get(curve.len().min(13).saturating_sub(1)),
        ) {
            if let (Some(va), Some(vb)) = (a.value, b.value) {
                if va != 0.0 && a.symbol != b.symbol {
                    let pct = (vb / va - 1.0) * 100.0;
                    let state = if vb >= va {
                        "contango"
                    } else {
                        "backwardation"
                    };
                    resp.notes.insert(
                        "slope".into(),
                        format!("{state} {}%", fmt_num(Some(pct), 1)),
                    );
                }
            }
        }
        resp.tables.push(
            TableBuilder::new("contracts")
                .text(
                    "symbol",
                    rows.iter().map(|c| Some(c.symbol.clone())).collect(),
                )
                .text(
                    "month",
                    rows.iter().map(|c| Some(month_code(c.month))).collect(),
                )
                .num("value", rows.iter().map(|c| c.value).collect())
                .text(
                    "kind",
                    rows.iter()
                        .map(|c| Some(if c.settle { "settle" } else { "last" }.to_owned()))
                        .collect(),
                )
                .num(
                    "chg",
                    rows.iter()
                        .map(|c| c.value.zip(c.prev).map(|(v, p)| v - p))
                        .collect(),
                )
                .num("chg_pct", rows.iter().map(|c| c.chg_pct).collect())
                .num("open", rows.iter().map(|c| c.open).collect())
                .num("high", rows.iter().map(|c| c.high).collect())
                .num("low", rows.iter().map(|c| c.low).collect())
                .num("prev", rows.iter().map(|c| c.prev).collect())
                .num("volume", rows.iter().map(|c| c.volume).collect())
                .num("open_interest", rows.iter().map(|c| c.oi).collect())
                .num(
                    "to_front",
                    rows.iter()
                        .map(|c| c.value.zip(front).map(|(v, f)| v - f))
                        .collect(),
                )
                .text(
                    "expiry",
                    rows.iter().map(|c| Some(c.expiry.to_string())).collect(),
                )
                .num(
                    "expiry_rule",
                    rows.iter()
                        .map(|c| Some(if c.expiry_rule { 1.0 } else { 0.0 }))
                        .collect(),
                )
                .text(
                    "date",
                    rows.iter().map(|c| c.date.map(|d| d.to_string())).collect(),
                )
                .num(
                    "fresh",
                    rows.iter()
                        .map(|c| Some(if fresh(c) { 1.0 } else { 0.0 }))
                        .collect(),
                )
                .build(),
        );
        Ok(resp)
    }

    pub(crate) async fn comm_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let mut resp = BoardResp::empty(req, missing(YAHOO, true));
        let today = self
            .clock
            .now()
            .to_zoned_datetime(jiff::tz::TimeZone::UTC)
            .date();
        // Yahoo: the continuous fronts, the indices and every spread leg in one cached set.
        let mut quotes: Option<Arc<CommQuotes>> = None;
        if let Some(yahoo) = self.src.yahoo.clone() {
            let mut symbols: Vec<String> = ROOTS
                .iter()
                .filter(|r| matches!(r.src, Src::Yahoo(_)))
                .map(|r| format!("{}=F", r.root))
                .chain(INDICES.iter().map(|(s, ..)| (*s).to_owned()))
                .collect();
            for s in SPREADS {
                symbols.extend(spread_legs(s, today).1.into_iter().filter_map(|l| l.3));
            }
            symbols.dedup();
            let snap = self
                .comm
                .get("comm", move || async move {
                    yahoo_batch(&yahoo, &symbols).await
                })
                .await;
            resp.source = source_of(&snap, as_of, YAHOO, true);
            resp.refreshing = snap.refreshing;
            quotes = snap.visible(as_of).map(|(q, _)| Arc::new(q.clone()));
        }
        // B3: the front settlement of each agri root (brapi).
        let mut b3: BTreeMap<&str, Contract> = BTreeMap::new();
        let mut b3_state = None;
        for r in ROOTS.iter().filter(|r| r.src == Src::B3) {
            let (src, _, strip) = self.strip(r, as_of).await;
            if let Some(c) = strip.and_then(|s| s.rows.iter().find(|c| c.value.is_some()).cloned())
            {
                b3.insert(r.root, c);
            } else if b3_state.is_none() {
                b3_state = src.reason.clone();
            }
        }
        resp.notes
            .insert("b3".into(), b3_state.unwrap_or_else(|| "LIVE".to_owned()));
        let fresh = |d: Option<Date>| {
            d.is_some_and(|d| d >= today.checked_sub(FRESH_DAYS.days()).unwrap_or(today))
        };
        let q = |sym: &str| quotes.as_ref().and_then(|q| q.q.get(sym).cloned());
        // id, name, class, type, spread, source, exchange, location, unit, size, contract, last, prev, date, curve
        type Row = (
            String,
            String,
            &'static str,
            &'static str,
            Option<&'static str>,
            &'static str,
            String,
            &'static str,
            &'static str,
            String,
            Option<String>,
            Option<f64>,
            Option<f64>,
            Option<Date>,
            Option<&'static str>,
        );
        let mut rows: Vec<Row> = Vec::new();
        for r in ROOTS {
            let (contract, last, prev, date) = match r.src {
                Src::Yahoo(_) => match q(&format!("{}=F", r.root)) {
                    Some((l, p, d, n)) if fresh(d) => (n, Some(l), p, d),
                    _ => (None, None, None, None),
                },
                Src::B3 => b3.get(r.root).map_or((None, None, None, None), |c| {
                    (Some(c.symbol.clone()), c.value, c.prev, c.date)
                }),
                Src::Ice => (None, None, None, None),
            };
            rows.push((
                r.root.to_owned(),
                r.name.to_owned(),
                r.cls,
                "OUTRIGHT",
                None,
                r.ex,
                r.ex.to_owned(),
                r.loc,
                r.unit,
                r.size.to_owned(),
                contract,
                last,
                prev,
                date,
                Some(r.root),
            ));
        }
        for (sym, name, unit) in INDICES {
            let (last, prev, date) = q(sym)
                .filter(|x| fresh(x.2))
                .map_or((None, None, None), |x| (Some(x.0), x.1, x.2));
            rows.push((
                sym.to_owned(),
                name.to_owned(),
                "INDEX",
                "OUTRIGHT",
                None,
                "INDEX",
                "Index".into(),
                "GL",
                unit,
                String::new(),
                Some(sym.to_owned()),
                last,
                prev,
                date,
                None,
            ));
        }
        for s in SPREADS {
            let (month, legs) = spread_legs(s, today);
            let mut now = Vec::new();
            let mut before = Vec::new();
            let mut date = None;
            for (_, k, _, sym) in &legs {
                if let Some((l, p, d, _)) = sym.as_deref().and_then(q).filter(|x| fresh(x.2)) {
                    now.push((l, *k));
                    if let Some(p) = p {
                        before.push((p, *k));
                    }
                    date = date.max(d);
                }
            }
            let full = now.len() == legs.len();
            let last = if full { combine(s.8, &now) } else { None };
            let prev = if full && before.len() == legs.len() {
                combine(s.8, &before)
            } else {
                None
            };
            let kind = if s.3 == "RATIO" { "RATIO" } else { s.3 };
            rows.push((
                s.0.to_owned(),
                s.1.to_owned(),
                s.2,
                "SPREAD",
                Some(kind),
                "CALC",
                "Computed from legs".into(),
                s.5,
                s.4,
                String::new(),
                Some(month_code(month)),
                last,
                prev,
                if full { date } else { None },
                None,
            ));
        }
        // Facet filters and words.
        let want = |name: &str| param(req, name);
        let (cls, typ, src, loc, text) = (
            want("cls"),
            want("type"),
            want("src"),
            want("loc"),
            want("q"),
        );
        let parent = |c: &str| match c {
            "CRUDE" | "PRODUCTS" | "GAS" | "NGL" | "POWER" | "BIOFUEL" => "ENERGY",
            "GRAINS" | "OILSEEDS" | "SOFTS" | "LIVESTOCK" | "DAIRY" | "FIBER" | "FOREST" => "AGRI",
            "PRECIOUS" | "BASE" | "FERROUS" | "BATTERY" => "METALS",
            "CARBON" | "REC" | "RIN" => "ENV",
            _ => "",
        };
        let key = req.key.to_ascii_uppercase();
        rows.retain(|r| {
            cls.as_deref().is_none_or(|c| r.2 == c || parent(r.2) == c)
                && typ.as_deref().is_none_or(|t| r.3 == t)
                && src
                    .as_deref()
                    .is_none_or(|s| r.5 == s || (s == "EXCH" && r.5 != "CALC" && r.5 != "INDEX"))
                && loc.as_deref().is_none_or(|l| {
                    r.7 == l
                        || (l == "NA" && r.7 == "US")
                        || (l == "EU" && matches!(r.7, "NWE" | "NL" | "SEA" | "EUU"))
                })
                && text.as_deref().is_none_or(|w| {
                    w.split_whitespace().all(|w| {
                        r.0.contains(w)
                            || r.1.to_ascii_uppercase().contains(w)
                            || spec(&r.0).is_some_and(|s| s.alias.contains(&w))
                    })
                })
                && (key == "*" || r.0 == key || root_of(&key).is_some_and(|s| s.root == r.0))
        });
        resp.notes.insert("rows".into(), rows.len().to_string());
        resp.tables.push(
            TableBuilder::new("products")
                .text("id", rows.iter().map(|r| Some(r.0.clone())).collect())
                .text("name", rows.iter().map(|r| Some(r.1.clone())).collect())
                .text("class", rows.iter().map(|r| Some(r.2.to_owned())).collect())
                .text("type", rows.iter().map(|r| Some(r.3.to_owned())).collect())
                .text(
                    "spread",
                    rows.iter().map(|r| r.4.map(str::to_owned)).collect(),
                )
                .text(
                    "source",
                    rows.iter().map(|r| Some(r.5.to_owned())).collect(),
                )
                .text("exchange", rows.iter().map(|r| Some(r.6.clone())).collect())
                .text(
                    "location",
                    rows.iter().map(|r| Some(r.7.to_owned())).collect(),
                )
                .text("unit", rows.iter().map(|r| Some(r.8.to_owned())).collect())
                .text(
                    "size",
                    rows.iter()
                        .map(|r| Some(r.9.clone()).filter(|s| !s.is_empty()))
                        .collect(),
                )
                .text("contract", rows.iter().map(|r| r.10.clone()).collect())
                .num("last", rows.iter().map(|r| r.11).collect())
                .num(
                    "chg",
                    rows.iter()
                        .map(|r| r.11.zip(r.12).map(|(a, b)| a - b))
                        .collect(),
                )
                .num(
                    "chg_pct",
                    rows.iter()
                        .map(|r| {
                            r.11.zip(r.12)
                                .filter(|(_, b)| *b != 0.0)
                                .map(|(a, b)| (a - b) / b.abs() * 100.0)
                        })
                        .collect(),
                )
                .text(
                    "date",
                    rows.iter().map(|r| r.13.map(|d| d.to_string())).collect(),
                )
                .text(
                    "curve",
                    rows.iter().map(|r| r.14.map(str::to_owned)).collect(),
                )
                .build(),
        );
        Ok(resp)
    }

    pub(crate) async fn cfvl_board(
        self: &Arc<Self>,
        req: &BoardReq,
        as_of: Timestamp,
    ) -> BoardResult {
        let key = if req.key == "*" {
            "OIL".to_owned()
        } else {
            req.key.to_ascii_uppercase()
        };
        let family = FAMILIES
            .iter()
            .find(|f| f.0 == key)
            .or_else(|| {
                let r = root_of(&key)?;
                FAMILIES
                    .iter()
                    .find(|f| f.2.iter().any(|c| c.5.iter().any(|l| l.0 == r.root)))
            })
            .ok_or((INVALID_ARGUMENT, "unknown CFVL family or root"))?;
        let tenor = param(req, "tenor").unwrap_or_else(|| "SPECIFIC".into());
        if !matches!(tenor.as_str(), "SPECIFIC" | "ROLLING" | "HYBRID") {
            return Err((INVALID_ARGUMENT, "tenor: SPECIFIC, ROLLING or HYBRID"));
        }
        let n = |name: &str, d: i32, hi: i32| {
            param(req, name)
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(d)
                .clamp(0, hi)
        };
        let (months, quarters, years) =
            (n("months", 10, 24), n("quarters", 5, 12), n("years", 3, 6));
        let target = param(req, "fx").unwrap_or_else(|| "DEFAULT".into());
        if !matches!(target.as_str(), "DEFAULT" | "USD" | "EUR" | "BRL") {
            return Err((INVALID_ARGUMENT, "fx: DEFAULT, USD, EUR or BRL"));
        }
        let b3_family = family.0 == "B3";
        let mut resp = BoardResp::empty(
            req,
            missing(if b3_family { BRAPI } else { YAHOO }, !b3_family),
        );
        // The strips of the family's roots, fetched together.
        let mut roots: Vec<&'static Root> = Vec::new();
        for c in family.2 {
            for l in c.5 {
                if let Some(r) = spec(l.0) {
                    if !roots.iter().any(|x| x.root == r.root) {
                        roots.push(r);
                    }
                }
            }
        }
        let mut tasks = Vec::new();
        for r in &roots {
            let this = Arc::clone(self);
            let r: &'static Root = r;
            tasks.push((r, tokio::spawn(async move { this.strip(r, as_of).await })));
        }
        let mut strips: HashMap<&str, Arc<Strip>> = HashMap::new();
        let mut first_live = None;
        let mut first_other = None;
        for (r, t) in tasks {
            let Ok((src, refreshing, strip)) = t.await else {
                continue;
            };
            resp.refreshing |= refreshing;
            if r.src == Src::Ice {
                continue;
            }
            match strip {
                Some(s) => {
                    strips.insert(r.root, s);
                    first_live.get_or_insert(src);
                }
                None => {
                    first_other.get_or_insert(src);
                }
            }
        }
        if let Some(s) = first_live.or(first_other) {
            resp.source = s;
        }
        // FX for the EUR legs and the currency switch.
        let mut fx: (Option<f64>, Option<f64>) = (None, None);
        if let Some(yahoo) = self.src.yahoo.clone() {
            let snap = self
                .comm
                .get("fx", move || async move {
                    yahoo_batch(&yahoo, &["EURUSD=X".to_owned(), "BRL=X".to_owned()]).await
                })
                .await;
            if let Some((q, _)) = snap.visible(as_of) {
                fx = (
                    q.q.get("EURUSD=X").map(|x| x.0),
                    q.q.get("BRL=X").map(|x| x.0),
                );
            }
        }
        resp.notes.insert("eurusd".into(), fmt_num(fx.0, 4));
        resp.notes.insert("usdbrl".into(), fmt_num(fx.1, 4));
        let today = as_of.to_zoned_datetime(jiff::tz::TimeZone::UTC).date();
        let pricers: HashMap<&str, Pricer> = roots
            .iter()
            .filter_map(|r| {
                strips
                    .get(r.root)
                    .map(|s| (r.root, Pricer::new(r, s, today)))
            })
            .collect();
        let tenors = tenor_rows(today, &tenor, months, quarters, years);
        let factor = |cur: Option<&str>| -> Option<f64> {
            if target == "DEFAULT" {
                return Some(1.0);
            }
            let Some(cur) = cur else { return Some(1.0) };
            let usd = match cur {
                "USD" => Some(1.0),
                "USX" => Some(0.01),
                "EUR" => fx.0,
                "BRL" => fx.1.filter(|r| *r != 0.0).map(|r| 1.0 / r),
                _ => None,
            }?;
            let out = match target.as_str() {
                "USD" => Some(1.0),
                "EUR" => fx.0.filter(|r| *r != 0.0).map(|r| 1.0 / r),
                "BRL" => fx.1,
                _ => None,
            }?;
            Some(usd * out)
        };
        let mut moves = Vec::new();
        let mut cols: Vec<MatrixCol> = family.2.iter().map(|_| Default::default()).collect();
        for t in &tenors {
            let cells: HashMap<&str, Option<Avg>> = roots
                .iter()
                .map(|r| (r.root, pricers.get(r.root).and_then(|p| t.average(p))))
                .collect();
            for (i, c) in family.2.iter().enumerate() {
                let mut now = Vec::new();
                let mut before = Vec::new();
                let mut main = None;
                let mut ok = true;
                for (root, k, eur) in c.5 {
                    let Some(Some(a)) = cells.get(root) else {
                        ok = false;
                        break;
                    };
                    let k = if *eur { fx.0.map(|r| k * r) } else { Some(*k) };
                    let Some(k) = k else {
                        ok = false;
                        break;
                    };
                    main.get_or_insert_with(|| a.main.clone());
                    now.push((a.value, k));
                    before.push(a.prev.map(|p| (p, k)));
                }
                let f = factor(c.3);
                let v = if ok {
                    combine(c.6, &now).zip(f).map(|(v, f)| v * f)
                } else {
                    None
                };
                let p = if ok && before.iter().all(Option::is_some) {
                    let b: Vec<(f64, f64)> = before.into_iter().flatten().collect();
                    combine(c.6, &b).zip(f).map(|(v, f)| v * f)
                } else {
                    None
                };
                if let (Some(v), Some(p)) = (v, p) {
                    if p != 0.0 && v != p {
                        moves.push((
                            c.0,
                            t.label.clone(),
                            main.clone(),
                            (v - p) / p.abs() * 100.0,
                            p,
                            v,
                        ));
                    }
                }
                cols[i].0.push(v);
                cols[i].1.push(p);
                cols[i].2.push(main);
            }
        }
        resp.notes.insert("family".into(), family.0.to_owned());
        resp.notes.insert("family_name".into(), family.1.to_owned());
        resp.notes.insert("tenor".into(), tenor.clone());
        resp.notes.insert("fx".into(), target.clone());
        resp.notes.insert("method".into(), "average of the reference listed contract over the weekdays of each tenor; spreads from those averages".into());
        let mut matrix = TableBuilder::new("matrix")
            .text(
                "tenor",
                tenors.iter().map(|t| Some(t.label.clone())).collect(),
            )
            .text(
                "section",
                tenors.iter().map(|t| Some(t.sec.to_owned())).collect(),
            )
            .num(
                "partial",
                tenors
                    .iter()
                    .map(|t| Some(if t.partial { 1.0 } else { 0.0 }))
                    .collect(),
            );
        for (i, (v, p, m)) in cols.into_iter().enumerate() {
            matrix = matrix
                .num(&format!("c{i}"), v)
                .num(&format!("c{i}_prev"), p)
                .text(&format!("c{i}_main"), m);
        }
        resp.tables.push(matrix.build());
        let c = family.2;
        let unit_of = |cur: Option<&str>, unit: &str| -> String {
            if target == "DEFAULT" || cur.is_none() {
                return unit.to_owned();
            }
            let per = unit.split_once('/').map_or("", |(_, b)| b);
            format!("{}/{per}", target)
        };
        // Column headers of the matrix (`c0` → "WTI", with its unit).
        for (i, x) in c.iter().enumerate() {
            resp.notes.insert(
                format!("label_c{i}"),
                format!("{} ({})", x.1, unit_of(x.3, x.2)),
            );
        }
        resp.tables.push(
            TableBuilder::new("columns")
                .text(
                    "id",
                    c.iter()
                        .enumerate()
                        .map(|(i, _)| Some(format!("c{i}")))
                        .collect(),
                )
                .text("code", c.iter().map(|x| Some(x.0.to_owned())).collect())
                .text("label", c.iter().map(|x| Some(x.1.to_owned())).collect())
                .text("unit", c.iter().map(|x| Some(unit_of(x.3, x.2))).collect())
                .num("decimals", c.iter().map(|x| Some(f64::from(x.4))).collect())
                .text(
                    "roots",
                    c.iter()
                        .map(|x| Some(x.5.iter().map(|l| l.0).collect::<Vec<_>>().join(",")))
                        .collect(),
                )
                .build(),
        );
        moves.sort_by(|a, b| b.3.total_cmp(&a.3));
        let mut pick: Vec<_> = moves.iter().filter(|m| m.3 > 0.0).take(5).collect();
        pick.extend(moves.iter().rev().filter(|m| m.3 < 0.0).take(5));
        resp.tables.push(
            TableBuilder::new("moves")
                .text(
                    "column",
                    pick.iter().map(|m| Some(m.0.to_owned())).collect(),
                )
                .text("tenor", pick.iter().map(|m| Some(m.1.clone())).collect())
                .text("contract", pick.iter().map(|m| m.2.clone()).collect())
                .num("pct", pick.iter().map(|m| Some(m.3)).collect())
                .num("prev", pick.iter().map(|m| Some(m.4)).collect())
                .num("value", pick.iter().map(|m| Some(m.5)).collect())
                .build(),
        );
        Ok(resp)
    }
}

/// An average over a tenor's pricing days.
#[derive(Debug, Clone)]
pub struct Avg {
    pub value: f64,
    pub prev: Option<f64>,
    pub main: String,
}

/// Prices a day by its reference contract.
pub struct Pricer {
    month_conv: bool,
    gap: i32,
    pts: Vec<PricePoint>,
    floor: Option<Date>,
}

impl Pricer {
    fn new(r: &Root, s: &Strip, today: Date) -> Self {
        let fresh = |d: Option<Date>| {
            d.is_some_and(|d| d >= today.checked_sub(FRESH_DAYS.days()).unwrap_or(today))
        };
        let mut pts: Vec<_> = s
            .rows
            .iter()
            .filter(|c| fresh(c.date))
            .filter_map(|c| Some((c.expiry, c.month, c.symbol.clone(), c.value?, c.prev)))
            .collect();
        pts.sort_by_key(|p| (p.0, p.1));
        let mut floor = None;
        if !r.month_conv && r.src != Src::B3 {
            if let Some(first) = pts.iter().map(|p| p.1).min() {
                let mut mm = ym(first.0, first.1, -1);
                for _ in 0..12 {
                    let letter = ALL.as_bytes()[usize::try_from(mm.1 - 1).unwrap_or(0)];
                    if r.cyc.as_bytes().contains(&letter) {
                        break;
                    }
                    mm = ym(mm.0, mm.1, -1);
                }
                floor = Some(rule_expiry(r.roll, mm));
            }
        }
        Self {
            month_conv: r.month_conv,
            gap: r.gap,
            pts,
            floor,
        }
    }

    fn contract(&self, d: Date) -> Option<&PricePoint> {
        if self.floor.is_some_and(|f| d <= f) {
            return None;
        }
        if self.month_conv {
            return self.pts.iter().find(|p| p.1 == (d.year(), d.month()));
        }
        let p = self.pts.iter().find(|p| p.0 >= d)?;
        let ahead = (i32::from(p.1 .0) - i32::from(d.year())) * 12 + i32::from(p.1 .1)
            - i32::from(d.month());
        (ahead <= self.gap).then_some(p)
    }
}

/// One matrix row.
pub struct Tenor {
    pub sec: &'static str,
    pub label: String,
    pub partial: bool,
    pub days: Vec<Date>,
}

impl Tenor {
    fn average(&self, p: &Pricer) -> Option<Avg> {
        if self.days.is_empty() {
            return None;
        }
        let mut tot = 0.0;
        let mut pre = Some(0.0);
        let mut weight: BTreeMap<&str, usize> = BTreeMap::new();
        for d in &self.days {
            let c = p.contract(*d)?;
            tot += c.3;
            pre = pre.zip(c.4).map(|(a, b)| a + b);
            *weight.entry(c.2.as_str()).or_default() += 1;
        }
        let n = self.days.len() as f64;
        Some(Avg {
            value: tot / n,
            prev: pre.map(|x| x / n),
            main: weight
                .iter()
                .max_by_key(|(_, w)| **w)
                .map(|(s, _)| (*s).to_owned())
                .unwrap_or_default(),
        })
    }
}

fn pricing_days(a: Date, b: Date) -> Vec<Date> {
    let mut out = Vec::new();
    let mut d = a;
    while d <= b {
        if is_bd(d) {
            out.push(d);
        }
        d = d.tomorrow().unwrap_or(Date::MAX);
    }
    out
}

fn month_days(mm: (i16, i8)) -> Vec<Date> {
    let a = first_of(mm);
    let b = first_of(ym(mm.0, mm.1, 1)).yesterday().unwrap_or(a);
    pricing_days(a, b)
}

fn plus_months(d: Date, k: i32) -> Date {
    let (y, m) = ym(d.year(), d.month(), k);
    let last = first_of(ym(y, m, 1)).yesterday().map_or(28, |x| x.day());
    Date::new(y, m, d.day().min(last)).unwrap_or(d)
}

const MON: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The tenors (PersonalBB `tenor_rows`): calendar months, quarters (a started quarter
/// holds its remaining months) and calendar years, or rolling windows.
#[must_use]
pub fn tenor_rows(as_of: Date, kind: &str, months: i32, quarters: i32, years: i32) -> Vec<Tenor> {
    let first = ym(as_of.year(), as_of.month(), 1);
    let mut out = Vec::new();
    let rolling = |out: &mut Vec<Tenor>, sec: &'static str, n: i32, width: i32, unit: &str| {
        for k in 0..n {
            let a = plus_months(as_of, k * width).tomorrow().unwrap_or(as_of);
            let b = plus_months(as_of, (k + 1) * width);
            out.push(Tenor {
                sec,
                label: format!("{}{unit}", k + 1),
                partial: false,
                days: pricing_days(a, b),
            });
        }
    };
    if kind == "ROLLING" {
        rolling(&mut out, "M", months, 1, "M");
    } else {
        for k in 0..months {
            let mm = ym(first.0, first.1, k);
            out.push(Tenor {
                sec: "M",
                label: format!(
                    "{}-{:02}",
                    MON[usize::try_from(mm.1 - 1).unwrap_or(0)],
                    mm.0 % 100
                ),
                partial: false,
                days: month_days(mm),
            });
        }
    }
    if kind == "SPECIFIC" {
        let mut mm = first;
        for _ in 0..quarters {
            let q = (mm.1 - 1) / 3 + 1;
            let mut members = vec![mm];
            while (members[members.len() - 1].1 - 1) % 3 != 2 {
                let l = members[members.len() - 1];
                members.push(ym(l.0, l.1, 1));
            }
            let partial = members.len() < 3;
            let days = members.iter().flat_map(|m| month_days(*m)).collect();
            out.push(Tenor {
                sec: "Q",
                label: format!("Q{q}-{:02}", mm.0 % 100),
                partial,
                days,
            });
            let l = members[members.len() - 1];
            mm = ym(l.0, l.1, 1);
        }
        let y0 = first.0 + i16::from(first.1 != 1);
        for k in 0..years {
            let yr = y0 + i16::try_from(k).unwrap_or(0);
            let days = (1..=12).flat_map(|m| month_days((yr, m))).collect();
            out.push(Tenor {
                sec: "Y",
                label: format!("Cal-{:02}", yr % 100),
                partial: false,
                days,
            });
        }
    } else {
        rolling(&mut out, "Q", quarters, 3, "Q");
        rolling(&mut out, "Y", years, 12, "Y");
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().unwrap()
    }

    #[test]
    fn roots_symbols_and_rules() {
        assert_eq!(root_of("wti").unwrap().root, "CL");
        assert_eq!(root_of("CLF27.NYM").unwrap().root, "CL");
        assert_eq!(root_of("CL=F").unwrap().root, "CL");
        assert_eq!(root_of("DI1F27").unwrap().root, "DI1");
        assert_eq!(yahoo_symbol("CL", "NYM", (2027, 1)), "CLF27.NYM");
        assert_eq!(b3_month("CCMF27"), Some((2027, 1)));
        // WTI Jan-27: the 25th of Dec-26 is a Friday holiday → 24th, 3 business days back.
        assert_eq!(rule_expiry("cl", (2027, 1)), d("2026-12-21"));
        assert_eq!(rule_expiry("ng", (2027, 1)), d("2026-12-29"));
        assert_eq!(next_month(ALL, d("2026-12-10"), 20), (2027, 1));
    }

    #[test]
    fn tenors_follow_the_calendar() {
        let t = tenor_rows(d("2026-12-10"), "SPECIFIC", 2, 2, 1);
        let labels: Vec<_> = t.iter().map(|t| t.label.as_str()).collect();
        assert_eq!(labels, ["Jan-27", "Feb-27", "Q1-27", "Q2-27", "Cal-27"]);
        assert!(!t[2].partial);
        let r = tenor_rows(d("2026-12-10"), "ROLLING", 1, 1, 0);
        assert_eq!(r[0].days.first(), Some(&d("2026-12-11")));
    }

    #[test]
    fn pricer_averages_the_reference_contract() {
        let r = spec("CL").unwrap();
        let mk = |sym: &str, mm, v| Contract {
            symbol: sym.into(),
            month: mm,
            expiry: rule_expiry("cl", mm),
            expiry_rule: true,
            value: Some(v),
            prev: Some(v - 1.0),
            chg_pct: None,
            settle: true,
            date: Some(d("2026-12-09")),
            open: None,
            high: None,
            low: None,
            volume: None,
            oi: None,
        };
        let s = Strip {
            rows: vec![
                mk("CLF27.NYM", (2027, 1), 60.0),
                mk("CLG27.NYM", (2027, 2), 61.0),
                mk("CLH27.NYM", (2027, 3), 62.0),
            ],
        };
        let p = Pricer::new(r, &s, d("2026-12-10"));
        let t = tenor_rows(d("2026-12-10"), "SPECIFIC", 1, 0, 0);
        // January 2027 days are priced by Feb-27 until its expiry (Jan 20), then Mar-27.
        let a = t[0].average(&p).unwrap();
        assert!(a.value > 61.0 && a.value < 62.0);
        assert_eq!(a.prev.map(|x| (a.value - x).round()), Some(1.0));
    }
}
