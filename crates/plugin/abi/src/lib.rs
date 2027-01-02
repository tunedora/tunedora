#![doc = include_str!("../README.md")]
#![allow(non_camel_case_types, reason = "C 규격의 이름을 그대로 쓴다")]

/// CLAP 표준. 고치지 않고 그대로 쓴다
pub use clap_sys as clap;

pub mod sample;
