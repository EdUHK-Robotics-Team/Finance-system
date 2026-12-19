//! 客户端与服务端共用的业务规则：数据模型、状态机、编号、汇率折算、导入导出。
pub mod bom;
pub mod evidence;
pub mod excel;
pub mod fo_docx;
pub mod model;
pub mod rates;
pub mod updates;

pub use model::*;
pub use rates::{History, RateCheck};
pub use updates::older_than;
