//! Kagaz core: find printers and scanners, understand what they can do, and
//! talk to them. The CLI and the desktop app are thin layers over this crate.

pub mod accounts;
pub mod bluetooth;
pub mod cameras;
pub mod device;
pub mod discovery;
pub mod dns;
pub mod drivers;
pub mod explain;
pub mod extras;
pub mod fans;
pub mod intercom;
pub mod ipp;
pub mod lights;
pub mod localtime;
pub mod media;
pub mod mp4;
pub mod nearby;
pub mod output;
pub mod paths;
pub mod places;
pub mod print;
#[cfg(target_os = "linux")]
pub mod private_share;
pub mod purifiers;
pub mod remote;
#[cfg(target_os = "linux")]
pub mod rest;
pub mod scan;
pub mod select;
pub mod tools;
pub mod tv;

pub use device::{Device, Protocol, Service, UsbInfo};
pub use discovery::{discover, DiscoverOptions};
pub use explain::{explain, open_ports, Explanation, Host, Os, Status, Verdict};
pub use select::{find, SelectError};
