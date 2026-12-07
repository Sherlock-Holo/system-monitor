//! `define_manifest!(App)`：编译期读取本包根目录的 `nsh.json`（及其 `theme` 指向的主题文件），
//! 用 `nsh_core` / `nsh_base` 的权威解析器校验全部字段，再生成 `Manifest` 与 `Manifest::DATA`。
//!
//! 清单里的任何错误——未知的窗口键、非法的外观取值、坏掉的主题文件、本运行时不予授予的能力——
//! 都在 `cargo build` 时变成编译错误，而不是等应用跑起来才在日志里发现。

use std::path::{Path, PathBuf};

use nsh_base::Theme;
use nsh_core::access::Capabilities;
use nsh_core::desktop::MainWindowOptions;
use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::quote;
use serde_json::{Map, Value};

/// 没有 `window.defaultSize` 时的初始尺寸，与平台的默认值一致。
const DEFAULT_WINDOW_SIZE: (i32, i32) = (1200, 800);

#[proc_macro]
pub fn define_manifest(input: TokenStream) -> TokenStream {
    let root = syn::parse_macro_input!(input as syn::Path);

    expand(root)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand(root: syn::Path) -> syn::Result<TokenStream2> {
    let dir = std::env::var_os("CARGO_MANIFEST_DIR").map(PathBuf::from);
    let dir = dir.ok_or_else(|| Spec::error("CARGO_MANIFEST_DIR is not set"))?;
    let spec = Spec::read(&dir)?;

    let manifest_path = spec.manifest_path.to_string_lossy().into_owned();
    let name = &spec.name;
    let app_id = &spec.app_id;
    let version = &spec.version;
    let build = spec.build;
    let appearance = &spec.appearance;
    let window_title = &spec.window_title;
    let (width, height) = spec.window_size;
    let theme = &spec.theme;
    let window_json = &spec.window_json;
    let schemes = spec.schemes.iter();
    let capabilities_json = match &spec.capabilities_json {
        Some(json) => quote!(::core::option::Option::Some(#json)),

        None => quote!(::core::option::Option::None),
    };

    Ok(quote! {
        // 让 rustc 记住这份清单：改动 `nsh.json` 会重新展开本宏。
        const _: &str = ::core::include_str!(#manifest_path);

        /// 本应用的 `nsh.json` 清单。
        pub struct Manifest;

        impl Manifest {
            /// 编译期清单数据。
            pub const DATA: ::nsh_manifest::ManifestData = ::nsh_manifest::ManifestData {
                name: #name,
                app_id: #app_id,
                version: #version,
                build: #build,
                appearance: #appearance,
                window_title: #window_title,
                window_size: (#width, #height),
                theme_json: #theme,
                main_window_json: #window_json,
                url_schemes: &[#(#schemes),*],
                capabilities_json: #capabilities_json,
            };

            /// 应用的显示名。
            pub fn name() -> &'static str {
                Self::DATA.name
            }

            /// 反向域名形式的应用 id。
            pub fn app_id() -> &'static str {
                Self::DATA.app_id
            }

            /// 版本号。
            pub fn version() -> &'static str {
                Self::DATA.version
            }

            /// 构建号。
            pub fn build() -> u64 {
                Self::DATA.build
            }

            /// 主窗口标题。
            pub fn window_title() -> &'static str {
                Self::DATA.window_title
            }

            /// 主窗口的初始尺寸。
            pub fn window_size() -> (i32, i32) {
                Self::DATA.window_size
            }

            /// 应用要求的明暗外观。
            pub fn appearance() -> ::nsh_manifest::Appearance {
                Self::DATA.appearance
            }

            /// 主题文件的内容（`nsh.json` 未配置主题时为 `None`）。
            pub fn theme_json() -> ::core::option::Option<&'static str> {
                Self::DATA.theme_json
            }

            /// 主窗口的启动选项（`nsh.json` 的 `"window"`）。
            pub fn main_window() -> ::nsh_manifest::MainWindowOptions {
                Self::DATA.main_window()
            }

            /// 以应用根组件为内容的引擎根。
            pub fn root() -> ::nsh_manifest::Root {
                Self::DATA.root::<#root>()
            }
        }
    })
}

/// 编译期读并校验过的 `nsh.json`。
struct Spec {
    name: String,
    app_id: String,
    version: String,
    build: u64,
    /// `Appearance` 变体的完整路径。
    appearance: TokenStream2,
    window_title: String,
    window_size: (i32, i32),
    /// `theme_json` 字段的值表达式。
    theme: TokenStream2,
    /// 原样的 `"window"` 对象，运行时交给 `MainWindowOptions::from_json`。
    window_json: String,
    schemes: Vec<String>,
    capabilities_json: Option<String>,
    manifest_path: PathBuf,
}

impl Spec {
    fn read(dir: &Path) -> syn::Result<Self> {
        let manifest_path = dir.join("nsh.json");
        let text = std::fs::read_to_string(&manifest_path).map_err(|e| {
            Self::error(format!("reading `{}` failed: {e}", manifest_path.display()))
        })?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| Self::error(format!("`{}`: {e}", manifest_path.display())))?;
        let object = value
            .as_object()
            .ok_or_else(|| Self::error("nsh.json is a JSON object"))?;

        let name = Self::required_str(object, "name")?.to_owned();
        let app_id = Self::required_str(object, "id")?.to_owned();
        let version = Self::optional_str(object, "version")?
            .unwrap_or("0.0.0")
            .to_owned();
        let build = Self::build(object)?;
        let appearance = Self::appearance(object)?;
        let theme = Self::theme(dir, object)?;
        let window = Self::window(object)?;
        let schemes = Self::schemes(object)?;
        let capabilities_json = Self::capabilities(object)?;

        Ok(Self {
            window_title: window.title.unwrap_or_else(|| name.clone()),
            window_size: window.size,
            window_json: window.json,
            name,
            app_id,
            version,
            build,
            appearance,
            theme,
            schemes,
            capabilities_json,
            manifest_path,
        })
    }

    fn build(object: &Map<String, Value>) -> syn::Result<u64> {
        match object.get("build") {
            None | Some(Value::Null) => Ok(0),

            Some(Value::Number(number)) => number
                .as_u64()
                .ok_or_else(|| Self::error("\"build\" is a non-negative integer")),

            Some(other) => Err(Self::error(format!(
                "\"build\" is a non-negative integer, not {other}"
            ))),
        }
    }

    fn appearance(object: &Map<String, Value>) -> syn::Result<TokenStream2> {
        let Some(value) = object.get("appearance").filter(|value| !value.is_null()) else {
            return Ok(quote!(::nsh_manifest::Appearance::System));
        };

        let Some(name) = value.as_str() else {
            return Err(Self::error(format!(
                "\"appearance\" is \"light\", \"dark\" or \"system\", not {value}"
            )));
        };

        match name {
            "system" => Ok(quote!(::nsh_manifest::Appearance::System)),

            "light" => Ok(quote!(::nsh_manifest::Appearance::Light)),

            "dark" => Ok(quote!(::nsh_manifest::Appearance::Dark)),

            other => Err(Self::error(format!(
                "\"appearance\": {other:?} is not \"light\", \"dark\" or \"system\""
            ))),
        }
    }

    /// `"theme"`：文件路径编译成 `include_str!`（文件改动会触发重编），内联对象直接编译进二进制。
    /// 内容用 `nsh_base` 的主题解析器读一遍：读不懂、或含它不认识的条目，都是编译错误。
    fn theme(dir: &Path, object: &Map<String, Value>) -> syn::Result<TokenStream2> {
        let Some(value) = object.get("theme").filter(|value| !value.is_null()) else {
            return Ok(quote!(::core::option::Option::None));
        };

        match value {
            Value::String(path) => {
                let file = dir.join(path);
                let text = std::fs::read_to_string(&file)
                    .map_err(|e| Self::error(format!("\"theme\": `{}`: {e}", file.display())))?;
                Self::check_theme(&text, &file.display().to_string())?;
                let file = file.to_string_lossy().into_owned();

                Ok(quote!(::core::option::Option::Some(
                    ::core::include_str!(#file)
                )))
            }

            Value::Object(_) => {
                let json = serde_json::to_string(value)
                    .map_err(|e| Self::error(format!("\"theme\": {e}")))?;
                Self::check_theme(&json, "\"theme\"")?;

                Ok(quote!(::core::option::Option::Some(#json)))
            }

            other => Err(Self::error(format!(
                "\"theme\" is a file path or a `cssVars` object, not {other}"
            ))),
        }
    }

    /// 主题必须被解析器整份读下：含它不认识的条目，说明键名写错或用了更新的格式。
    fn check_theme(json: &str, at: &str) -> syn::Result<()> {
        let (_, ignored) = Theme::from_json_lenient(json)
            .map_err(|e| Self::error(format!("\"theme\": {at}: {}", e.0)))?;
        if !ignored.is_empty() {
            return Err(Self::error(format!(
                "\"theme\": {at}: unrecognized entries: {}",
                ignored.join("; ")
            )));
        }

        Ok(())
    }

    /// `"window"`：交给 `nsh_core` 的 `MainWindowOptions::from_json`，键集合与取值由它判定。
    fn window(object: &Map<String, Value>) -> syn::Result<WindowSpec> {
        let Some(value) = object.get("window").filter(|value| !value.is_null()) else {
            return Ok(WindowSpec::default());
        };

        let options = MainWindowOptions::from_json(value)
            .map_err(|e| Self::error(format!("\"window\": {e}")))?;

        let title = options.attributes.title.filter(|title| !title.is_empty());
        let size = options.default_size.map_or(DEFAULT_WINDOW_SIZE, |size| {
            (size.width.0.round() as i32, size.height.0.round() as i32)
        });
        let json =
            serde_json::to_string(value).map_err(|e| Self::error(format!("\"window\": {e}")))?;

        Ok(WindowSpec { title, size, json })
    }

    fn schemes(object: &Map<String, Value>) -> syn::Result<Vec<String>> {
        let Some(value) = object.get("schemes").filter(|value| !value.is_null()) else {
            return Ok(Vec::new());
        };

        let items = value
            .as_array()
            .ok_or_else(|| Self::error(format!("\"schemes\" is a list, not {value}")))?;

        items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| Self::error(format!("\"schemes\": {item} is not a scheme name")))
            })
            .collect()
    }

    /// `"capabilities"`：本运行时不予授予的能力是编译错误——它们不会生效，只会静默失效。
    fn capabilities(object: &Map<String, Value>) -> syn::Result<Option<String>> {
        let Some(value) = object.get("capabilities").filter(|value| !value.is_null()) else {
            return Ok(None);
        };

        let (_, dropped) = Capabilities::from_json_lenient(value)
            .map_err(|e| Self::error(format!("\"capabilities\": {e}")))?;
        if !dropped.is_empty() {
            return Err(Self::error(format!(
                "\"capabilities\": not granted by this nsh: {}",
                dropped.join("; ")
            )));
        }
        let json = serde_json::to_string(value)
            .map_err(|e| Self::error(format!("\"capabilities\": {e}")))?;

        Ok(Some(json))
    }

    /// 必需的非空字符串：空 id 会让应用的数据目录退化成空路径段。
    fn required_str<'a>(object: &'a Map<String, Value>, key: &str) -> syn::Result<&'a str> {
        let value = Self::optional_str(object, key)?
            .ok_or_else(|| Self::error(format!("nsh.json: \"{key}\" is required")))?;
        if value.trim().is_empty() {
            return Err(Self::error(format!("nsh.json: \"{key}\" is empty")));
        }

        Ok(value)
    }

    fn optional_str<'a>(object: &'a Map<String, Value>, key: &str) -> syn::Result<Option<&'a str>> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(None),

            Some(Value::String(value)) => Ok(Some(value)),

            Some(other) => Err(Self::error(format!("\"{key}\" is a string, not {other}"))),
        }
    }

    fn error(message: impl std::fmt::Display) -> syn::Error {
        syn::Error::new(Span::call_site(), message.to_string())
    }
}

/// 从已校验的 `"window"` 里取出生成代码要用的静态值。
struct WindowSpec {
    title: Option<String>,
    size: (i32, i32),
    /// 原样的 `"window"` 对象，运行时交给 `MainWindowOptions::from_json`。
    json: String,
}

impl Default for WindowSpec {
    fn default() -> Self {
        Self {
            title: None,
            size: DEFAULT_WINDOW_SIZE,
            json: "{}".to_owned(),
        }
    }
}
