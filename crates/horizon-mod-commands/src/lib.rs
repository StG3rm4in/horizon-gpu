//! The native command tree and its adapter to Brigadier.
#![forbid(unsafe_code)]

pub mod argument_kinds;
pub mod command_tree;

use argument_kinds::{custom_value, nbt_value, resource_or_tag_value};
pub use command_tree::{
    BaseTree, command_tree, command_tree_accepting, command_tree_for, register_dispatcher,
    required_level, runs_at, usage_nodes,
};
use horizon_client_core::registries::SelectorToken;
pub use horizon_client_core::{registries::CommandSender, text::Text};
pub use horizon_command as brigadier;
use horizon_command::{
    Arg, ArgType, CommandError, Context, Dispatcher, Range, Registries, Suggestion,
};
use mod_vocab::{CommandArgument, CommandArgumentValue, Identifier};
use serde_json::Value;
use std::collections::HashMap;

/// The root of each usage that sets a denied text: the first usage of a root that sets one
/// answers for it, so a usage's own level still decides who runs the command.
pub fn denied_texts(usages: &[mod_vocab::Command]) -> HashMap<String, String> {
    let mut texts = HashMap::new();
    for usage in usages {
        let Some(text) = &usage.denied else {
            continue;
        };
        let root = usage.usage.split(' ').next().unwrap_or_default();
        texts.entry(root.to_owned()).or_insert_with(|| text.clone());
    }
    texts
}

/// The root message only applies below the root's traversal level.
pub fn denied_for<'a>(
    levels: &HashMap<String, u8>,
    denied: &'a HashMap<String, String>,
    line: &str,
    permission: u8,
) -> Option<&'a str> {
    let name = line.split(' ').next().unwrap_or_default();
    if permission >= *levels.get(name)? {
        return None;
    }
    denied.get(name).map(String::as_str)
}

/// Traversal and execution are separate. A public child can open a protected prefix.
pub fn executable_at(node: &Value, permission: u8) -> bool {
    node["executable"].as_bool().unwrap_or(false)
        && node["execution_level"].as_u64().unwrap_or(0) <= u64::from(permission)
}

/// The native report retained for a client. Packet encoding still assigns node and parser IDs.
pub fn tree_for(tree: &Value, permission: u8) -> Value {
    let mut tree = tree.clone();
    fn prune(node: &mut Value, permission: u8) {
        if let Some(children) = node.get_mut("children").and_then(Value::as_object_mut) {
            children.retain(|_, child| {
                if required_level(child) > permission {
                    return false;
                }
                if child["executable"] == true && !executable_at(child, permission) {
                    child["executable"] = false.into();
                }
                prune(child, permission);
                true
            });
        }
    }
    prune(&mut tree, permission);
    tree
}

/// The frozen base selections validated when the installed mods registered their tokens.
pub fn selector_tokens() -> Vec<SelectorToken> {
    mod_vocab::__private::entity_selector_types()
        .map(|(name, base)| SelectorToken {
            name: name.to_owned(),
            tooltip: base.tooltip.clone(),
            players_only: base.players_only,
            limit: base.limit.map_or(usize::MAX, |limit| limit as usize),
            sort: match base.sort {
                mod_vocab::SelectorSort::Nearest => "nearest",
                mod_vocab::SelectorSort::Furthest => "furthest",
                mod_vocab::SelectorSort::Random => "random",
                _ => "arbitrary",
            },
        })
        .collect()
}

/// A completion request carries only the input up to the cursor, with its chat slash removed.
pub fn complete(
    dispatcher: &Dispatcher,
    command: &str,
    registries: &Registries,
) -> (Range, Vec<Suggestion>) {
    let parse = dispatcher.parse(command, registries);
    dispatcher.client_suggestions(&parse, command.len(), registries)
}

/// Apply the server's suggestion count limit after the completion hook.
pub fn limit_suggestions(suggestions: &mut Vec<Suggestion>) {
    suggestions.truncate(1000);
}

/// Convert parsed nodes into API arguments. Only resolving world data requires a host.
pub fn resolve_arguments(
    dispatcher: &Dispatcher,
    context: Context,
    mut resolve_world: impl FnMut(Arg, Option<ArgType>) -> Result<CommandArgumentValue, CommandError>,
) -> Result<(Vec<String>, Vec<CommandArgument>), CommandError> {
    use CommandArgumentValue as Value;
    let mut arguments = Vec::with_capacity(context.args.len());
    for argument in context.args {
        let ty = argument_kinds::parsed_type(dispatcher, &context.nodes, argument.range);
        let value = match argument.value {
            Arg::Str(text) if matches!(ty, Some(ArgType::Nbt)) => nbt_value(&text)?,
            // A player_name takes a name and cannot resolve a selector.
            Arg::Entity(_) if matches!(ty, Some(ArgType::GameProfile)) => {
                return Err(CommandError::tr("argument.entity.notfound.player", &[]));
            }
            Arg::Str(value) => Value::String(value),
            Arg::Int(value) => Value::Integer(value),
            Arg::Long(value) => Value::Long(value),
            Arg::Double(value) => Value::Number(value),
            Arg::Bool(value) => Value::Boolean(value),
            Arg::Resource(id) if matches!(ty, Some(ArgType::ResOrTagKey(_))) => {
                resource_or_tag_value(&id)?
            }
            Arg::Resource(id) if !matches!(ty, Some(ArgType::Dimension)) => Value::Id(
                Identifier::parse(&id).map_err(|_| CommandError::tr("command.failed", &[]))?,
            ),
            Arg::Custom { kind, value } => custom_value(&kind, value),
            world => resolve_world(world, ty)?,
        };
        arguments.push(CommandArgument::new(argument.name, value));
    }
    Ok((context.literals, arguments))
}

/// A registered native node succeeds only when a listener handles its invocation.
pub fn run_handler(invoke: impl FnOnce(&mut bool)) -> Result<i32, CommandError> {
    let mut ran = false;
    invoke(&mut ran);
    if ran {
        Ok(1)
    } else {
        Err(CommandError::tr("command.unknown.command", &[]))
    }
}
