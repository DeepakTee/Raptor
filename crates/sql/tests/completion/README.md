# Completion cases

Each case is a query and what Raptor must suggest in it. Write cases from the PRD, never from
what the engine happens to do. They live in `cases/*.txt`; any new `.txt` file there is found
by itself.

```
case: update second column
rule: suggest.set
sql: UPDATE customers SET name = 'a', em|
first: email
```

- `case:` starts a case and gives it a name that no other case has.
- `rule:` says which rules it tests. `rules.txt` lists them.
- `sql:` is the query, with `|` as the cursor. Repeat the word for more lines. So a query cannot use the `||` operator.
- The rest says what to expect. A case can have several expectations, and all must hold.
- Lines that start with `#` are notes.

## What to expect

| Line | Meaning |
| --- | --- |
| `first: id, name` | The list starts with these, in this order |
| `exactly: id, name` | These and nothing else, in this order |
| `include: id, name` | Offered, anywhere in the list |
| `exclude: id, name` | Not offered |
| `before: id, name` | Both offered, in this order, with anything between them |
| `count: 4` | The list has this many entries |
| `popup: none` | Nothing is offered, on request or while typing |
| ``inserts: group => `group` `` | What accepting an entry inserts |
| `result: name => SELECT name` | The whole query after accepting an entry |
| `detail: email => varchar(255)` | The entry's type or table contains this |
| `kind: id => key column` | The entry's icon |
| `comment: id => Some text` | The entry's comment |
| `inline: ail` | The gray text; `inline: none` for none |
| `errors: column nme, table ordrs` | What is underlined; `errors: none` for nothing. No cursor |

Names are what the popup shows: no backticks, and no table or schema in front. Two entries may
have the same name, as when two tables have an `id`; `inserts`, `detail` and the others then
need only one of them to fit. Enum values include their quotes, and join conditions are written
in full. Separate names with a comma and a space.

A kind in brackets stands for any entry of that kind: `exclude: [function]`. The kinds are
`column`, `key column`, `table`, `view`, `query table`, `schema`, `alias`, `function`,
`routine`, `keyword`, `snippet`, `value`, `join condition` and `all columns`.

A file that starts with `language: postgres` is about PostgreSQL. Its cases use version 18
unless they say otherwise, and mostly `catalog: postgres`.

## Settings

| Line | Without it |
| --- | --- |
| `catalog: extended` | `shop` |
| `schema: billing`, or `schema: none` | `shop` is the current schema |
| `server: 8.0.36` | 8.4.0 |
| `modes: ANSI_QUOTES` | No SQL modes |
| `table names: ignore case` | `Orders` and `orders` are two tables |
| `recent: products, orders` | Nothing accepted before. Most recent first |
| `trigger: typed` | The user pressed the shortcut |

| Catalog | Holds |
| --- | --- |
| `shop` | The PRD's `shop` and `billing` |
| `postgres` | The PRD's schemas, `public`, `pg_catalog`, overloaded functions and names with capitals |
| `extended` | The same plus views, routines, odd names, and double, composite and self-referring keys |
| `cased` | `Orders` and `orders` |
| `names only` | The PRD's schemas before their columns have loaded |
| `billing loading` | `shop` complete, `billing` with names only |
| `empty` | Nothing |
| `large` | 5,000 generated tables, 4,000 of them in `app_0` |

`catalogs.rs` defines them.

## Running

```bash
cargo test -p raptor-sql --test completion                      # everything
CASE="union" cargo test -p raptor-sql --test completion cases   # cases with this in their name, pending or not
```

`pending:` in a case, or at the top of a file for all its cases, means that a failure is
counted but does not fail the test. Remove it once the engine is ready.
