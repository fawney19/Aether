//! 架构守卫独立测试目标。
//!
//! 读取 Cargo 元数据、Rust 语法树和源码，检查目录、命名与领域依赖边界。
//! 独立运行，不启动 AppState 或加载网关私有类型。
mod architecture;
