# 代码检查

如果遇到了你不认识的 rust 语法，不要乱改，需要看 rust-analyzer 是否有报错

- 如果 rust-analyzer 没有报错，那么就是没问题的
- 如果 rust-analyzer 报错但是 cargo clippy 没报错，那么就是没问题的

# 代码质量约束

代码必须使用 Rust Edition 2024 风格来编写。

代码标准必须达到"明显没有问题"：结构清楚、边界清楚、错误路径可读、类型表达意图，避免依靠隐含约定或偶然可用的状态。实现时优先让数据模型、trait 和消息类型表达不变量，少用散落的字符串和临时状态。

不得滥用 `#[must_use]`。

不允许新增任何 `#[allow(dead_code)]`。

不得新增任何本项目代码引起的 `cargo clippy` warn，除非是依赖本身导致的。

不得重复 `use` 已经在 prelude 里面的内容。

## 依赖版本

`Cargo.toml` 中新增或修改的依赖版本必须写完整的 `x.y.z`，不得只写 `x.y`。例如使用 `libc = "0.2.191"`，不要写 `libc = "0.2"`。

## 空行

先跑 `cargo fmt`，再按下面习惯补空行（rustfmt 不管这些）。

用空行标出语义边界，一步一事：

- 连续的校验 / `let` / 构造之间：做完一步空一行，再写下一步
- `match` 各实质分支之间空一行（短分支也一样）
- 结构体字段按语义分组，组与组之间空一行；字段上的 `///` 紧贴该字段
- 一组相关的 `spawn` / 任务绑定之间空一行
- 解释性 `//` 紧贴它所说明的下一句；与上一段逻辑之间先空一行
- 先算出中间值，空一行，再 `Ok(...)` / `return`，避免把很长的闭包直接塞进 `Ok(...)`

```rust
// 不好：整段挤在一起，或 Ok(很长的闭包)
// 好：
let hop = self.peers.connected(assigned.path.relay).and_then(|peer| {
    // ...
    Some(Hop::new(peer, frame, flow.key))
});

Ok(hop)
```

## 导入路径

优先直接 `use` 类型本身，使用时写短名，不要写 `crate::xxx::yyy::Z` 或 `std::xxx::yyy::Z` 这类完整路径。

- 类型在当前文件**不会冲突**：直接导入并使用短名，例如 `use foo::Bar` 后写 `Bar`。
- 类型在当前文件**会冲突**：用 `as` 起别名绕开，例如 `use foo::Message as FooMessage`。
- 如果使用的不是类型而是**普通函数**，可以仅导入倒数第二内层，例如 `std::path::absolute` 可以导入 `std::path` 然后使用 `path::absolute`。
- 如果使用的是 macro，跟普通函数同样处理。
- 没有直观别名可选时：保留一层 parent，例如 `foo::Message`；仍不要写 `crate::...` 完整路径。

## 类型推断

1. 优先使用类型推导，在可以推导出类型时，**绝对**不写类型标记。
2. 如果需要写类型标记，只写必须部分，例如可以写 `collect::<HashMap<_, _>>()` 而**不是** `collect::<HashMap<String, String>>()`。在使用 `_` 不够使用时，只标记必须的，可以推导的则不写，例如如果 map value 不能推断，key 类型可以，则写 `collect::<HashMap<_, String>>()`
3. 优先在函数/方法调用方里写必要的类型标记，例如可以写 `let n = "1".parse::<i32>()` 而**不是** `let n: i32 = "1".parse()`

## Clone 写法

对已实现 `Clone` 的类型，直接调用 `.clone()`，不要写 `Arc::clone(&value)` 等 `Type::clone(&x)` 形式。

## pin macro

必须使用标准库的 `std::pin::pin!` macro。

## 测试取舍

只测试重点路径和功能：边界条件、错误路径、状态机/并发、与外部系统的契约。不为显而易见正确的代码写测试（derive 宏展开、简单转发、库本身的行为）。一个功能的测试不超过 10 个，抓重点。

## 测试模块导入

`#[cfg(test)] mod tests` 必须放在源文件末尾，位于所有生产代码（类型定义、`impl`、常量等）之后。

`#[cfg(test)] mod tests` 中优先写 `use super::*`，复用父模块本地定义的符号（类型、函数、`pub(crate)` 项等）。父模块的 `use crate::...` 不会被子模块继承；tests 里缺少什么，就在 `mod tests` 内直接补 `use crate::...` 或 `use std::...`。不要为测试在父模块写 `pub(crate) use` 或 `#[cfg(test)] pub(crate) use`。

## 函数归属

逻辑应优先写成主要操作对象的 method（有 `self`）或 associated function（无 `self`），不要写成模块级裸函数，也不要挂在无关类型上；外部 crate 类型无法直接 `impl` 时，先用本地 newtype 包装。serde 的 `deserialize_with` / `serialize_with` / `skip_serializing_if` 回调除外。

## 类型选择

能用 enum 表达有限集合的地方，不用 `String` 或 `int` 裸写法。外部规范中的固定标签集合应映射为 enum。

## 异步 trait（AFIT）

定义异步 trait 时，trait 侧使用返回 `impl Future` 的同步方法签名；具体类型实现时直接写 `async fn`：

```rust
pub trait Example {
    fn load(&self, id: &Id) -> impl Future<Output = Result<Item, Error>> + Send;
}

impl Example for FileExample {
    async fn load(&self, id: &Id) -> Result<Item, Error> {
        // ...
    }
}
```

不要在实现里再包一层 `fn load(...) -> impl Future { self.load_inner(...) }` 转发。需要复用的逻辑应提取为私有 `async fn` 辅助方法，由 trait 实现直接调用。

返回 `dyn Trait` 或需要对象安全的异步方法时，可继续使用 `async-trait`。

# 设计系统与复用边界

- 所有颜色、圆角、字体与动效令牌集中在 `theme.json`、`src/ui/palette.rs` 与 `src/ui/motion.rs`，表现层与功能页禁止出现裸颜色字面量。
- 业务视图（`resources` / `processes` / `filesystems` / `dialogs`）只组合 `src/ui/` 样式控件层，不直接拼装 `nsh_base` 裸控件。
- 动效规范与检查清单见 `DESIGN.md`。
- `crates/nsh-manifest`、`crates/nsh-manifest-macros`、`crates/nsh-csd` 为从参考仓库原封复制的基础设施 crate，不改动其源码。

# 代码提交

除非主动要求，否则**永远**不允许使用 `git commit` 提交代码
