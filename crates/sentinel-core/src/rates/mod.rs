//! Brazilian rates core of SPEC-0030 (pure, no I/O). The Tesouro bond engine and the swap
//! helpers live in [`crate::rates_br`]; this module holds the Copom-implied policy path.

pub mod copom;
