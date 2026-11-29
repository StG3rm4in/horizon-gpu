use super::*;
use crate::{
    ChoiceArgument, Command, CommandArgumentValue, Flow, Hooks, ModEntry, RegisterCommandsEvent,
    Registrar, RegistrationContext, RunModCommandEvent, ServerHost,
};

struct Probe;

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        registrar.register_command_argument("mode", ChoiceArgument::new(["press", "furnace"]));
    }

    fn register_commands(&self, _: &mut dyn ServerHost, event: &mut RegisterCommandsEvent<'_>) {
        event.commands.extend([
            Command::new("probe_native public"),
            Command::op(
                "probe_native debug <mode:probe:mode> <target:player_name>",
                2,
            ),
            Command::op("probe_staff", 2).denied_message("Staff only."),
            Command::op("probe_hidden", 2),
        ]);
    }

    fn run_mod_command(
        &self,
        host: &mut dyn ServerHost,
        event: &mut RunModCommandEvent<'_>,
    ) -> Flow {
        assert_eq!(event.source.permission().level(), 2);
        assert!(matches!(event.source, CommandSource::Player { .. }));
        assert_eq!(event.command.literals, ["probe_native", "debug"]);
        assert_eq!(
            event.command.argument("mode"),
            Some(&CommandArgumentValue::Custom {
                kind: "probe:mode".into(),
                value: "press".into(),
            })
        );
        assert_eq!(
            event.command.argument("target"),
            Some(&CommandArgumentValue::String("Alex".into()))
        );
        host.commands().feedback(Text::literal("Pressed")).unwrap();
        Flow::Cancel
    }
}

#[test]
fn a_native_command_completes_and_runs_only_for_operators() {
    let mods = vec![ModEntry::new("probe", Box::new(Probe))].into();
    with_commands(mods, |harness| {
        assert!(harness.problems.is_empty(), "{:?}", harness.problems);
        harness.registries.players.push("Alex".to_owned());

        let tree = harness.tree(2);
        let debug = &tree["children"]["probe_native"]["children"]["debug"];
        assert_eq!(
            debug["children"]["mode"]["suggestions"],
            "minecraft:ask_server"
        );
        let plain = harness.tree(0);
        assert!(plain["children"]["probe_native"]["children"]["public"].is_object());
        assert!(
            plain["children"]["probe_native"]["children"]
                .get("debug")
                .is_none()
        );
        assert!(plain["children"].get("probe_staff").is_none());

        let partial = "/probe_native debug pr Alex";
        let completion = harness.complete(partial, 22, 2);
        assert_eq!(completion.range, (20, 22));
        assert_eq!(completion.suggestions.len(), 1);
        assert_eq!(completion.suggestions[0].text, "press");
        let line = completion.suggestions[0].apply(partial);
        assert_eq!(line, "/probe_native debug press Alex");

        let names = "/probe_native debug press al";
        let completion = harness.complete(names, names.len(), 2);
        assert_eq!(completion.range, (26, 28));
        assert_eq!(completion.suggestions.len(), 1);
        assert_eq!(completion.suggestions[0].apply(names), line);

        let run = harness.run(&line, 2);
        assert_eq!(run.result, Ok(1));
        assert_eq!(run.feedback, [Text::literal("Pressed")]);

        let branch = "/probe_native d";
        assert_eq!(
            harness.complete(branch, branch.len(), 2).suggestions[0].text,
            "debug"
        );
        assert!(
            harness
                .complete(branch, branch.len(), 0)
                .suggestions
                .is_empty()
        );
        assert!(harness.complete(partial, 22, 0).suggestions.is_empty());
        let refused = harness.run(&line, 0);
        assert_eq!(refused.result.unwrap_err().key, "command.unknown.argument");
        assert!(refused.feedback.is_empty());

        let denied = harness.run("/probe_staff", 0).result.unwrap_err();
        assert_eq!(denied.message, EngineText::literal("Staff only."));
        let unknown = harness.run("/probe_hidden", 0).result.unwrap_err();
        assert_eq!(unknown.key, "command.unknown.command");
    })
    .unwrap();
}
