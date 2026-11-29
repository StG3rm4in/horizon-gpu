//! The native command tree and its adapter to Brigadier.
#![forbid(unsafe_code)]

pub mod argument_kinds;

use argument_kinds::{
    CommandArguments, UNCENTERED, argument_type, custom_value, nbt_value, parser, resource_parser,
};
use horizon_client_core::registries::SelectorToken;
pub use horizon_client_core::{registries::CommandSender, text::Text};
pub use horizon_command as brigadier;
use horizon_command::{
    Arg, ArgType, CommandError, Context, Dispatcher, Range, Registries, Suggestion,
};
use mod_vocab::{CommandArgument, CommandArgumentValue, Identifier};
use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// The report's name of an operator level (`commands.json`'s
/// `permissions`).
const LEVELS: [&str; 5] = ["", "moderators", "gamemasters", "admins", "owners"];

/// One parsed word of a usage: its key in the tree and its node, without
/// children.
fn usage_nodes(
    usage: &str,
    custom: &CommandArguments,
) -> Result<Vec<(String, Value, bool)>, String> {
    let mut out = Vec::new();
    let mut optional_seen = false;
    let mut greedy_seen = false;
    for (index, word) in usage.split_whitespace().enumerate() {
        if greedy_seen {
            return Err(format!("`{usage}`: a text argument must be last"));
        }
        let (inner, optional) = if let Some(w) = word.strip_prefix('<') {
            (w.strip_suffix('>'), false)
        } else if let Some(w) = word.strip_prefix('[') {
            (w.strip_suffix(']'), true)
        } else {
            if optional_seen {
                return Err(format!("`{usage}`: `{word}` follows an optional argument"));
            }
            if !argument_kinds::command_word(word, index == 0) {
                return Err(format!("`{usage}`: `{word}` is not a command word"));
            }
            out.push((word.to_owned(), json!({"type": "literal"}), false));
            continue;
        };
        let Some((name, kind)) = inner.and_then(|w| w.split_once(':')) else {
            return Err(format!("`{usage}`: `{word}` is not `<name:kind>`"));
        };
        if optional_seen && !optional {
            return Err(format!("`{usage}`: `{word}` follows an optional argument"));
        }
        let resource = kind
            .strip_prefix("resource:")
            .map(|registry| resource_parser(registry).map_err(|e| format!("`{usage}`: {e}")))
            .transpose()?;
        let builtin =
            resource.or_else(|| parser(kind).map(|(parser, properties, _)| (parser, properties)));
        let (parser, properties, greedy, custom) = match builtin {
            Some((parser, properties)) => (parser, properties, kind == "text", None),
            None => {
                let Some(argument) = custom.get(kind) else {
                    return Err(format!("`{usage}`: unknown kind `{kind}`"));
                };
                let (properties, greedy) = match std::panic::catch_unwind(
                    std::panic::AssertUnwindSafe(|| argument.kind()),
                )
                .map_err(|_| format!("`{usage}`: argument type `{kind}` panicked"))?
                {
                    mod_vocab::CommandArgumentKind::Word => (json!({"type": "word"}), false),
                    mod_vocab::CommandArgumentKind::Greedy => (json!({"type": "greedy"}), true),
                    _ => {
                        return Err(format!(
                            "`{usage}`: argument type `{kind}` uses a kind this build cannot read"
                        ));
                    }
                };
                ("brigadier:string", properties, greedy, Some(kind))
            }
        };
        optional_seen |= optional;
        greedy_seen |= greedy;
        let mut node = json!({"type": "argument", "parser": parser});
        if !properties.is_null() {
            node["properties"] = properties;
        }
        if kind == "vec3_uncentered" {
            node[UNCENTERED] = true.into();
        }
        // A registered type goes out as a Brigadier string an unmodded client can read; it, the
        // free `id`, which has no list of its own, and `player_name`, which completes names but no
        // selectors, ask the server (the mods' `tab_complete`).
        if custom.is_some() || kind == "id" || kind == "player_name" {
            if let Some(id) = custom {
                node["custom_argument"] = id.into();
            }
            node["suggestions"] = "minecraft:ask_server".into();
        }
        out.push((name.to_owned(), node, optional));
    }
    if out.first().is_none_or(|n| n.1["type"] != "literal") {
        return Err(format!("`{usage}`: a command starts with its name"));
    }
    Ok(out)
}

/// Native mods' commands as a root in the commands report's format
/// (`lan::commands`, which sends each player what their level allows), and
/// each command's traversal level: the lowest of its usages. A node is runnable where
/// only optional arguments follow it, at the lowest level of those executable usages.
/// A command vanilla has (`vanilla`
/// answers) or a usage that doesn't parse is left out, with why.
pub fn command_tree(
    commands: &[mod_vocab::Command],
    vanilla: impl Fn(&str) -> bool,
    custom: &CommandArguments,
) -> (Value, HashMap<String, u8>, Vec<String>) {
    let mut root: Map<String, Value> = Map::new();
    let mut levels: HashMap<String, u8> = HashMap::new();
    let mut problems = Vec::new();
    for command in commands {
        let nodes = match usage_nodes(&command.usage, custom) {
            Ok(n) => n,
            Err(e) => {
                problems.push(e);
                continue;
            }
        };
        if vanilla(&nodes[0].0) {
            problems.push(format!("`{}`: vanilla has /{}", command.usage, nodes[0].0));
            continue;
        }
        // A rejected usage must not open an earlier executable prefix or lower its level.
        let mut children = &root;
        let mut conflict = None;
        for (name, node, _) in &nodes {
            let Some(entry) = children.get(name) else {
                break;
            };
            // `word` and `text` share a parser; their properties tell them apart, and a custom
            // kind shares the word (or greedy) properties with them.
            if entry["type"] != node["type"]
                || entry["parser"] != node["parser"]
                || entry["properties"] != node["properties"]
                || entry["custom_argument"] != node["custom_argument"]
                || entry[UNCENTERED] != node[UNCENTERED]
            {
                conflict = Some(name);
                break;
            }
            children = entry["children"]
                .as_object()
                .expect("working tree children");
        }
        if let Some(name) = conflict {
            problems.push(format!(
                "`{}`: `{name}` is another kind in an earlier usage",
                command.usage
            ));
            continue;
        }
        let mut children = &mut root;
        for (i, (name, node, _)) in nodes.iter().enumerate() {
            let runnable = nodes.get(i + 1).is_none_or(|n| n.2);
            let entry = children.entry(name.clone()).or_insert_with(|| {
                let mut n = node.clone();
                n["executable"] = false.into();
                n["level"] = 4.into();
                n
            });
            if runnable {
                entry["executable"] = true.into();
                let level = entry["execution_level"]
                    .as_u64()
                    .unwrap_or(4)
                    .min(command.level.into());
                entry["execution_level"] = level.into();
            }
            let level = entry["level"]
                .as_u64()
                .unwrap_or(4)
                .min(command.level.into());
            entry["level"] = level.into();
            if !entry["children"].is_object() {
                entry["children"] = Value::Object(Map::new());
            }
            children = entry["children"].as_object_mut().expect("made above");
        }
        let level = levels.entry(nodes[0].0.clone()).or_insert(4);
        *level = (*level).min(command.level);
    }
    let mut root = Value::Object(root);
    finish(&mut root);
    let tree = if levels.is_empty() {
        Value::Null
    } else {
        json!({"type": "root", "children": root})
    };
    (tree, levels, problems)
}

/// Turns the working `level` into the report's `permissions`, and drops
/// empty child lists.
fn finish(children: &mut Value) {
    let Some(map) = children.as_object_mut() else {
        return;
    };
    for node in map.values_mut() {
        let level = node["level"].as_u64().unwrap_or(0) as usize;
        let object = node.as_object_mut().expect("a node");
        object.remove("level");
        if level > 0 {
            object.insert(
                "permissions".into(),
                json!({"type": "require", "permission": {"level": LEVELS[level.min(4)]}}),
            );
        }
        if object
            .get("children")
            .is_some_and(|c| c.as_object().is_some_and(Map::is_empty))
        {
            object.remove("children");
        } else if let Some(c) = object.get_mut("children") {
            finish(c);
        }
    }
}

/// Add the already validated native report tree to the server's dispatcher.
pub fn register_dispatcher(
    dispatcher: &mut Dispatcher,
    tree: &Value,
    handler: &'static str,
    arguments: &CommandArguments,
    refusal_text: fn(mod_vocab::Text) -> Text,
) {
    fn add(
        dispatcher: &mut Dispatcher,
        parent: usize,
        children: &Map<String, Value>,
        handler: &'static str,
        arguments: &CommandArguments,
        refusal_text: fn(mod_vocab::Text) -> Text,
    ) {
        for (name, node) in children {
            let id = if node["type"] == "literal" {
                dispatcher.literal(parent, name)
            } else {
                dispatcher.argument(parent, name, argument_type(node, arguments, refusal_text))
            };
            dispatcher.requires(id, required_level(node));
            if node["executable"] == true {
                dispatcher.executes(id, handler);
                dispatcher.requires_execution(
                    id,
                    node["execution_level"]
                        .as_u64()
                        .expect("runnable usage level") as u8,
                );
            }
            if let Some(children) = node["children"].as_object() {
                add(dispatcher, id, children, handler, arguments, refusal_text);
            }
        }
    }
    if let Some(children) = tree["children"].as_object() {
        add(dispatcher, 0, children, handler, arguments, refusal_text);
    }
}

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

/// The report's traversal requirement, also used when sending the tree to clients.
pub fn required_level(node: &Value) -> u8 {
    node["permissions"]["permission"]["level"]
        .as_str()
        .and_then(|name| LEVELS.iter().position(|level| *level == name))
        .unwrap_or(0) as u8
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
            Arg::Double(value) => Value::Number(value),
            Arg::Bool(value) => Value::Boolean(value),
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
