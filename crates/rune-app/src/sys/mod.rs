//! 系统采集与进程控制层入口（直接共享主仓 `src/sys`，避免代码漂移）。

#[path = "../../../../src/sys/linux.rs"]
pub mod linux;

#[path = "../../../../src/sys/model.rs"]
pub mod model;

pub use linux::{ProcessSampler, ResourceSampler};
pub use model::*;
