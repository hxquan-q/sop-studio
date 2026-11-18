//! Sandboxed `craft:plugin@0.1.0` SOP authoring plugin (`isolate-step` & `align-jig`).
pub mod logic;

#[cfg(target_arch = "wasm32")]
mod wasm_guest {
    use crate::logic::{GuestError, HostCommands, dispatch_entry};

    wit_bindgen::generate!({
        path: "../../vendor/solidcraft/crates/craft-plugin/wit",
        world: "command-plugin",
    });

    struct WasmHost;

    impl HostCommands for WasmHost {
        fn run_command(&mut self, command: &str, args_json: &str) -> Result<String, GuestError> {
            craft::plugin::commands::run(command, args_json).map_err(|err| match err {
                craft::plugin::types::PluginError::CommandFailed(cf) => GuestError::CommandFailed {
                    command: cf.command,
                    reason: cf.reason,
                },
                craft::plugin::types::PluginError::InvalidInput(ff) => GuestError::InvalidInput {
                    field: ff.field,
                    reason: ff.reason,
                },
                other => GuestError::CommandFailed {
                    command: command.to_string(),
                    reason: format!("{other:?}"),
                },
            })
        }
    }

    struct SopAuthoringGuest;

    impl exports::craft::plugin::entry::Guest for SopAuthoringGuest {
        fn execute(
            entry: String,
            params: String,
        ) -> Result<String, craft::plugin::types::PluginError> {
            let mut host = WasmHost;
            dispatch_entry(&mut host, &entry, &params).map_err(|err| match err {
                GuestError::InvalidInput { field, reason } => {
                    craft::plugin::types::PluginError::InvalidInput(
                        craft::plugin::types::FieldFailure { field, reason },
                    )
                }
                GuestError::CommandFailed { command, reason } => {
                    craft::plugin::types::PluginError::CommandFailed(
                        craft::plugin::types::CommandFailure { command, reason },
                    )
                }
            })
        }
    }

    export!(SopAuthoringGuest);
}
