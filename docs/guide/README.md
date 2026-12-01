# Guides

Corral runs on `corral-next` with the Corral app and the Pi host; start with the
[app guide](../../apps/corral-app/README.md).

## Installed operator guides

Use **Settings → Help** in Corral App, or search and open from the shell:

```sh
corral-next guide search theme
corral-next guide open 'appearance#corral-app'
corral-next guide search --json inbox kinds
```

Both clients embed the guides below at build time. They need no daemon, checkout,
network or separate docs package. The guide list identifies the release version,
corpus digest and schema. IDs are the Markdown filename without `.md` and, for
sections, `#` plus the heading anchor. Links to material outside this corpus are
labeled external. Official builds point to the exact source commit; a local build
without an explicit `CORRAL_GUIDES_SOURCE_REVISION` shows the unbundled repository
path instead of guessing a version.

- [Publishing diagrams as task artifacts](agent-diagrams.md)
- [Reviewed repository lenses](repository-lenses.md)
- [Workflow diagram recipes](workflow-diagram-recipes.md)
- [Assistant sessions](assistants.md)
- [Appearance and reading themes](appearance.md)
- [Build sessions](build-sessions.md)
- [Configuration](configuration.md)
- [Registering a project](project-registration.md)
- [Configuration change sets](config-change-sets.md)
- [External harnesses: ACP profiles, sessions and task workers](external-harnesses.md)
- [Using the Corral skill in your own agent session](native-agent-skill.md)
- [corral-pi](corral-pi.md)
- [The workspace daemon](daemon.md)
- [Owner Inbox](inbox.md)
- [Automating board work (corral-next)](automations.md)
- [Extensions (corral-next)](extensions.md)
- [corral-pi guide](pi-native.md)
- [Native Corral Pi workbench](pi-panels.md)
- [Pi usage inspection](pi-usage.md)
- [Plan mode](plan-mode.md)
- [Task metadata in corral-next](task-metadata.md)

## Further reading (not installed)

- [Legacy pane profiles and the independent ACP pilot](../../tools/acp-pilot/README.md)

## Developing Corral

- [Gate cost policy](gate-costs.md)
- [Build cache (mbx pilot)](build-cache.md)
- [Load sandbox](load-sandbox.md)
- [Candidate repository guard](candidate-guards.md)
