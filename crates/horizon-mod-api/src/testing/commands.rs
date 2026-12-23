//! Exercise native server commands without opening a world or starting a client.

use super::FakeHost;
use crate::prelude::{EntitiesHost, PlayersHost};
use crate::{__private, CommandInvocation, CommandSource, Mods, PermissionLevel, Text};
use horizon_mod_commands as native;
use native::argument_kinds::{command_arguments, dimension_value, positional_value};
use native::brigadier::{Arg, ArgType, Dispatcher, vanilla};
use native::{CommandSender, Text as EngineText};
use serde_json::Value;
use std::collections::HashMap;

pub use native::brigadier::{CommandError, Range, Registries, Suggestion};

const HANDLER: &str = "native_mod_command";
const PLAYER: u128 = 1;
const NAME: &str = "CommandTester";

/// Install the mods for this thread and build their native server command tree.
///
/// Registration failures are returned before the callback runs. Refused command usages
/// are reported separately in [`Harness::problems`], as the server can use the rest.
pub fn with_commands<R>(
    mods: Mods,
    test: impl FnOnce(&mut Harness) -> R,
) -> Result<R, Vec<String>> {
    __private::initialize().map_err(|error| vec![error.to_owned()])?;
    mod_vocab::testing::with_parts_scope(|| {
        mod_vocab::testing::with_dispatch(mods, || {
            mod_vocab::testing::rebuild_parts(|| {
                __private::part_tests::install_parts_fixture(__private::mods())
            })?;
            Ok(test(&mut Harness::new()))
        })
    })
}

/// Native command registration and a single fake player source.
// no wire: a native test harness, never a guest value.
#[non_exhaustive]
pub struct Harness {
    dispatcher: Dispatcher,
    tree: Value,
    levels: HashMap<String, u8>,
    denied: HashMap<String, String>,
    /// Usages the server's tree builder refused.
    pub problems: Vec<String>,
    /// The fake world and services the mod's hooks use.
    pub host: FakeHost,
    /// Parser and completion inputs. Set `players` for online names and populate
    /// the relevant registry lists for resource, dimension, item and selector suggestions.
    pub registries: Registries,
    /// The command source's position in the fake level.
    pub position: [f64; 3],
    /// The command source's yaw and pitch.
    pub rotation: [f32; 2],
}

/// The server's reply, using UTF-8 byte offsets into the original line.
#[derive(Debug)]
// no wire: the native test harness's answer, never a guest value.
#[non_exhaustive]
pub struct Completion {
    /// The one replacement range shared by all suggestions in the packet.
    pub range: Range,
    /// The suggestions in server order.
    pub suggestions: Vec<Suggestion>,
}

/// Execution status and the feedback a mod sent to the fake source.
#[derive(Debug)]
// no wire: the native test harness's answer, never a guest value.
#[non_exhaustive]
pub struct Run {
    /// The native command's result or the server's refusal.
    pub result: Result<i32, CommandError>,
    /// This run's `host.commands().feedback` lines, in order.
    pub feedback: Vec<Text>,
}

impl Harness {
    fn new() -> Self {
        let mut host = FakeHost::new();
        let mut usages = Vec::new();
        mod_vocab::dispatch_register_commands(&mut host, &mut usages);
        let arguments = command_arguments(__private::installed_code_ids());
        let vanilla = vanilla::game_dispatcher();
        let (tree, levels, problems) =
            native::command_tree(&usages, |name| vanilla.find(name).is_some(), &arguments);
        let mut dispatcher = vanilla.clone();
        native::register_dispatcher(&mut dispatcher, &tree, HANDLER, &arguments, refusal_text);
        host.players.join(PLAYER, 1, host.level.level()).name = NAME.to_owned();
        host.players.acting = Some(PLAYER);
        Self {
            dispatcher,
            tree,
            levels,
            denied: native::denied_texts(&usages),
            problems,
            host,
            registries: Registries {
                selector_tokens: native::selector_tokens(),
                ..Registries::default()
            },
            position: [0.0; 3],
            rotation: [0.0; 2],
        }
    }

    /// The native portion of the player's tree in the report's JSON format.
    pub fn tree(&self, permission: u8) -> Value {
        native::tree_for(&self.tree, permission)
    }

    /// Complete a chat input at a UTF-8 byte boundary, including its optional slash.
    /// Panics when the cursor is outside the line or splits a character.
    pub fn complete(&mut self, line: &str, cursor: usize, permission: u8) -> Completion {
        let prefix = &line[..cursor];
        let command = prefix.strip_prefix('/').unwrap_or(prefix);
        let skip = prefix.len() - command.len();
        self.registries.permission = permission;
        self.registries.sender = Some(CommandSender {
            uuid: PLAYER,
            name: NAME.to_owned(),
        });
        let ((start, end), mut suggestions) =
            native::complete(&self.dispatcher, command, &self.registries);
        if __private::listened(crate::HookId::TabComplete) {
            let mut api_suggestions = suggestions
                .into_iter()
                .map(|entry| {
                    let mut suggestion = crate::Suggestion::new(entry.range, entry.text);
                    suggestion.tooltip = entry.tooltip;
                    suggestion.int_value = entry.int_value;
                    suggestion
                })
                .collect();
            mod_vocab::dispatch_tab_complete(
                &mut self.host,
                PLAYER,
                NAME,
                command,
                [start, end],
                &mut api_suggestions,
            );
            suggestions = api_suggestions
                .into_iter()
                .map(|entry| Suggestion {
                    range: entry.range,
                    text: entry.text,
                    tooltip: entry.tooltip,
                    int_value: entry.int_value,
                })
                .collect();
        }
        native::limit_suggestions(&mut suggestions);
        let range = (start + skip, end + skip);
        // The packet has one range even when a tab-complete listener supplies its own ranges.
        for suggestion in &mut suggestions {
            suggestion.range = range;
        }
        Completion { range, suggestions }
    }

    /// Run a chat input using the fake player's world and this permission level.
    /// Supply world-backed item or entity argument values with [`Self::run_with`].
    pub fn run(&mut self, line: &str, permission: u8) -> Run {
        self.run_with(line, permission, |_, _, _| {
            Err(CommandError::tr("command.failed", &[]))
        })
    }

    /// Run with a fixture resolver for arguments requiring live items or entities.
    ///
    /// The resolver receives only arguments that already passed the engine's parser and
    /// permission checks. Positions and dimensions use the fake level and source directly.
    pub fn run_with(
        &mut self,
        line: &str,
        permission: u8,
        mut resolve: impl FnMut(
            &mut FakeHost,
            Arg,
            Option<ArgType>,
        ) -> Result<crate::CommandArgumentValue, CommandError>,
    ) -> Run {
        self.host.commands.feedback.clear();
        let command = line.strip_prefix('/').unwrap_or(line);
        self.registries.permission = permission;
        let result = (|| {
            if let Some(text) = native::denied_for(&self.levels, &self.denied, command, permission)
            {
                return Err(CommandError::new(EngineText::literal(text)));
            }
            let parsed = self.dispatcher.parse(command, &self.registries);
            let (context, handler) = parsed.executable()?;
            if handler != HANDLER {
                return Err(CommandError::tr("command.unknown.command", &[]));
            }
            let (literals, arguments) =
                native::resolve_arguments(&self.dispatcher, context.clone(), |argument, ty| {
                    match argument {
                        Arg::Coords(coords) => Ok(positional_value(
                            ty.as_ref(),
                            &coords,
                            coords.position(self.position, self.rotation),
                            self.rotation,
                        )),
                        Arg::Resource(id) if matches!(ty, Some(ArgType::Dimension)) => {
                            dimension_value(&id, |id| self.host.level(id))
                        }
                        other => resolve(&mut self.host, other, ty),
                    }
                })?;
            let command = CommandInvocation::new(
                literals,
                arguments,
                self.host.level.level().dimension(),
                self.position,
            );
            let source = CommandSource::Player {
                player: self.host.player(PLAYER).expect("the command tester joined"),
                permission: PermissionLevel::from_level(i32::from(permission)),
            };
            native::run_handler(|ran| {
                mod_vocab::dispatch_run_mod_command(&mut self.host, &source, &command, ran);
            })
        })();
        Run {
            result,
            feedback: std::mem::take(&mut self.host.commands.feedback),
        }
    }
}

// The game keeps its full component bridge. The fixture needs a diagnostic even when its
// process has no language or client component state loaded.
fn refusal_text(message: Text) -> EngineText {
    if let Err(error) = message.validate_depth() {
        return EngineText::literal(error.to_string());
    }
    match message.content {
        crate::text::TextContent::Literal(text) => EngineText::literal(text),
        crate::text::TextContent::Translatable { key, .. } => EngineText::tr(&key, &[]),
        other => EngineText::literal(format!("{other:?}")),
    }
}

#[cfg(test)]
mod tests;
