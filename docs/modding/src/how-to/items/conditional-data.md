# Conditional data

Add a `neoforge:conditions` array to control whether a server JSON file loads.
Supported readers are
recipes, loot tables, item modifiers, predicates, enchantments, jukebox songs,
instruments, damage types, advancements, synchronized registry JSON, world-table
tags (including loot, damage, synchronized registry and function tags), and native item/block data maps.
Every condition must hold; a false condition omits the file. Mods can
[register conditions](load-conditions.md) for this same evaluator.
Register one handler per id using the read-only `RegistrationContext`. A handler
reads the condition's JSON from a borrowed raw value and validates its own
arguments. Invalid mod input must return `ConditionError`, never panic.

Ordinary JSON resources select the winning pack file first, then evaluate its
conditions before decoding the data. If the winner is omitted, a lower pack's
version does not return. Tags and data maps evaluate each layer before merging,
`replace`, or `remove`, so an omitted layer leaves lower entries intact. A damage
registry is frozen at world open; reloading reevaluates its tags, not its type
definitions. Generated item default components retain their prototype
lifetime and are not conditional data files.

`neoforge:mod_loaded` asks the owning resource generation's captured enabled
server-mod IDs, including active code-only native and WebAssembly mods, plus
`minecraft` always. Client-only, disabled and refused packages are absent;
resource namespaces are not mod IDs. Other supported forms are `neoforge:true`,
`neoforge:false`, `neoforge:not` (`value`), and `neoforge:and` / `neoforge:or` (`values`). A namespace
is owned only when a loaded mod registered at least one condition in it. Unknown
names there refuse reload, naming the file, condition and mod, at any depth in
these trees.
Foreign unknown names leave the file
absent and produce one ERROR-level log entry per candidate reload naming the
file and its distinct unknown ids (the vanilla view outside a reload logs per
evaluation). Every branch of `not`, `and` and `or` is visited, at every depth:
`or(true, othermod:unknown)` is absent even though its first branch is true.
Foreign unknown ids do not themselves refuse the whole reload.
A file without the conditions array loads normally. Successful reloads publish
changed enabled IDs together with the data generation, including command predicates
and item modifiers; retained readers keep
their old snapshot. Callback errors also refuse publication and keep the previous
usable generation. Native and wasm registrations use the same route.

## Conditions on items and item tags

Recipes and [hidden-item lists](../content-mods.md) also answer three conditions
on the load's items and item tags:

- `neoforge:item_exists` (`item`): the item is registered.
- `neoforge:tag_empty` (`tag`): the item tag holds no item.
- `horizon:tag_empty` (`tag`, optional `except`): the item tag holds no item
  other than those `except` lists. It is NeoForge's `tag_empty` with exceptions,
  for a mod whose own item is in the tag it asks about.

A tag counts only the items that are there: an optional entry
(`{"id": "magic:salt", "required": false}`) for a mod that isn't loaded doesn't
make it non-empty. A tag nobody defines is empty. Bare ids are vanilla's, and a
`#` before the tag is allowed. A shared function such as salt is one convention
tag, `#c:dusts/salt`, that every salt joins; nutrition loads its own salt recipe
only while no other salt is there:

```json
{
  "type": "minecraft:crafting_shapeless",
  "ingredients": ["minecraft:water_bucket", "#minecraft:coals"],
  "result": {"id": "nutrition:salt", "count": 2},
  "neoforge:conditions": [
    {"type": "horizon:tag_empty", "tag": "c:dusts/salt", "except": ["nutrition:salt"]}
  ]
}
```

Its [hidden-item list](../content-mods.md) carries the opposite condition, so the
salt also leaves the creative tabs and the recipe viewer's item list while
another salt is there.

The tags these conditions read are the same load's: the root's tag files
(vanilla's and the content mods', merged when the mods' root is built) with the
world's data packs' over them, so a pack that adds an item to `#c:dusts/salt`
leaves the recipe out at that `/reload`. Item tags are complete before any
condition reads them, because an item tag file's own `neoforge:conditions` are
not evaluated. So a tag can't hang on a tag: a tag file guarded by
`horizon:tag_empty` is refused, naming it, when the mods' root is built or the
item tags load.

The recipe load decides such a recipe with those items and tags. Every other
pass over the recipe files, on a server and on a client joining it (the loot
tables' `furnace_smelt` reads the smelting recipes), asks the recipe's
`horizon:tag_empty` with the same items and tags, so it keeps exactly the
recipes the recipe load keeps and logs no error.

Anywhere else that has no items to ask (a loot table, an advancement, a tag of
another registry), `horizon:tag_empty` is an error naming the file: the file is
left out, and a reload that collects condition errors (recipes do) is refused.
A `tag` that isn't a string or an `except` that isn't a list of ids is the same
error. `neoforge:item_exists` and `neoforge:tag_empty` there stay unknown, as
before, and leave the file out.
