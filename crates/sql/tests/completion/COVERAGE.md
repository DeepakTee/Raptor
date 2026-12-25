# Coverage

Which cases test each autocomplete rule in the PRD and TRD. Made from `rules.txt` and
the case files. After changing them, run:

```bash
UPDATE_COVERAGE=1 cargo test -p raptor-sql --test completion
```

## `when.typed`

The popup appears by itself after an identifier character, `.` or a backtick.

- typed letter
- typed dot
- typed backtick
- typed letters after a backtick
- typed letters between backticks
- typed parenthesis
- typed number

## `when.space`

It appears by itself after a space following a keyword that expects a name, such as `FROM` or `JOIN`, and after no other space.

- typed space after from
- typed space after join
- typed space after update
- typed space after insert into
- typed space after a table
- typed space after select
- typed space after a comma
- typed space after on leaves room for inline text

## `when.shortcut`

The shortcut opens it anywhere.

- shortcut after a table
- shortcut after a comma
- shortcut in an empty file

## `when.never`

Never inside comments or string literals.

- prd string
- single quoted string
- double quoted string
- string with a doubled quote
- string with an escaped quote
- unfinished string
- enum value inside quotes
- line comment
- hash comment
- block comment
- unfinished block comment
- line after a comment
- right after a string
- backslash escapes
- string gives no inline text

## `when.keys`

Tab or Enter accepts, Esc dismisses. Enter inserts a newline when the popup opened by itself and the typed word already matches exactly. Never auto-accept.

- Not here: the editor, M3-3

## `suggest.expression`

Select list, `WHERE`, `HAVING`, `ORDER BY`, `GROUP BY`: columns in scope, aliases, functions, keywords.

- prd select list
- prd delete column
- where columns
- having
- group by columns
- order by columns
- order by columns then aliases
- second select item
- select distinct
- function argument
- function name
- case expression
- right side of a comparison
- after and
- keywords after a condition
- keywords after order by
- keywords after group by
- delete where
- update where
- insert select
- update value

## `suggest.qualified`

After `alias.` or `table.`: only that source's columns.

- prd alias columns
- prd alias column prefix
- table name as qualifier
- qualifier in where
- qualifier in order by
- qualifier inside a function
- qualifier with schema and table
- quoted qualifier
- unknown qualifier
- qualifier in an insert select
- qualified column in the middle of a word
- qualifier after on
- right side of a condition
- update with an alias

## `suggest.schema`

After `schema.`: tables, views and routines in that schema.

- prd tables of a schema
- views and tables of a schema
- schema and table prefix
- schema after join
- schema after insert into
- procedures of a schema
- functions of a schema
- reserved table name after a schema
- quoted schema

## `suggest.table`

After `FROM`, `UPDATE`, `INTO`: tables, views, CTEs where valid, schemas.

- prd table prefix
- from
- from offers views
- from offers schemas
- from offers ctes
- from after a comma
- delete from
- update
- insert into
- replace into
- from in a subquery
- table in another schema
- table without a current schema
- table while another schema is current
- schema that needs quotes
- cte is not a target of update

## `suggest.join`

After `JOIN`: tables linked by a foreign key to those in scope, then other tables.

- prd join tables
- join back to the referring table
- left join
- join with several sources
- join prefix
- join across schemas
- join inserts the other schema
- join before more text
- join offers no columns
- join offers ctes

## `suggest.on`

After `ON`: full foreign-key conditions, then columns in scope.

- prd join condition
- condition with the key on the new table
- condition without aliases
- condition across schemas
- condition for the third table
- condition on two columns
- two possible conditions
- condition for a self join
- condition with a quoted alias
- condition then columns
- no key between the tables
- qualifier after on
- right side of a condition
- condition kind

## `suggest.insert`

`INSERT INTO t (`: columns of `t` not yet listed, plus an all-columns entry.

- prd insert columns
- insert into all columns
- insert skips columns after the cursor
- insert all remaining columns
- insert column prefix
- insert without a closing parenthesis
- insert into another schema
- replace columns
- insert all columns with quotes
- insert select
- insert offers nothing but columns

## `suggest.set`

After `SET` in `UPDATE`: columns of the target tables.

- prd update column
- update set
- update second column
- update value
- update several tables
- update with an alias

## `suggest.using`

`USING (`: columns common to both sides.

- using
- using several common columns
- using without a closing parenthesis

## `suggest.star`

Select list `*`: action to expand into a column list.

- expand star
- expand qualified star
- expand star over a join
- expand star of a cte
- expand star with odd names
- count star is not expanded
- multiplication is not expanded
- star before structure
- star over a table still loading

## `suggest.enum`

After an `ENUM` column and `=` or `IN (`: the allowed values.

- prd enum values
- enum with an alias
- enum in list
- enum later in a list
- enum keeps its own order
- enum value with a quote
- enum in update
- enum in a join
- no values for other columns
- no values after the comparison

## `suggest.start`

Statement start: statement keywords and snippets.

- shortcut in an empty file
- statement start
- statement start prefix
- start of the second statement
- start of a subquery

## `suggest.entry`

Each entry shows an icon, the name, and its type or owning table. Key columns are marked. Column comments appear in a side panel.

- condition kind
- column types
- key columns are marked
- column comment
- tables are marked

## `scope.unfinished`

Suggestions are right while the SQL is still incomplete.

- unfinished string
- unfinished block comment
- insert without a closing parenthesis
- using without a closing parenthesis
- trailing comma in the select list
- missing expression
- missing join table
- missing join condition
- open parenthesis in a condition
- open function call before from
- open case expression before from
- open subquery
- open cte
- extra commas
- no from yet
- broken statement

## `scope.whole-statement`

Read the whole statement, including text after the cursor.

- prd select list
- join before more text
- insert skips columns after the cursor
- from comes later

## `scope.alias`

Resolve aliases and joins.

- alias with as
- several joins
- comma join
- join in parentheses
- self join
- alias hides the table name
- columns of all joined tables
- join condition sees only earlier tables
- update join
- delete from several tables
- table of another schema

## `scope.cte`

Resolve CTEs, including recursive ones.

- prd cte columns
- from offers ctes
- join offers ctes
- expand star of a cte
- open cte
- cte with a column list
- cte that uses another
- cte seen from a later cte
- cte does not see a later one
- recursive cte sees itself
- recursive cte is offered inside itself
- cte hides a table
- schema name reaches the hidden table
- cte in a subquery
- cte before update
- cte is not a target of update
- cte ends with its statement
- star of a cte
- unknown column of a cte
- recursive cte

## `scope.derived`

Resolve derived tables.

- prd derived table columns
- derived table with star
- derived table with qualified star
- derived table with a column list
- nested derived tables
- derived table alias without as
- derived table with an unnamed expression
- derived table without qualifier
- derived table in a join
- derived table does not see its neighbours
- inner tables stay inside
- column in a table and a derived table
- unknown column of a derived table

## `scope.union`

Resolve `UNION`.

- prd union
- union names come from the first select
- first select of a union
- union all
- intersect
- union in parentheses
- order by after a union

## `scope.correlated`

Resolve correlated subqueries.

- prd correlated subquery
- open subquery
- inner columns come before outer ones
- subquery in the select list
- two levels of subqueries
- outer query does not see inner tables
- inner alias hides the outer one
- column in an inner and an outer table
- correlated names

## `scope.lateral`

Resolve `LATERAL`.

- lateral sees earlier tables
- lateral join
- lateral does not see later tables
- lateral output

## `scope.output`

CTEs and derived tables expose their output columns, including those from `SELECT *`.

- cte with a column list
- cte that uses another
- derived table with star
- derived table with qualified star
- derived table with a column list
- nested derived tables
- derived table alias without as
- derived table with an unnamed expression
- star of a cte
- union names come from the first select
- lateral output
- named output of a table still loading
- star of a table still loading

## `scope.select-alias`

Select aliases are offered in `GROUP BY`, `HAVING` and `ORDER BY`, not in `WHERE`.

- prd select alias in order by
- prd select alias in where
- order by columns then aliases
- order by after a union
- alias in group by
- alias in having
- alias without as
- alias that needs quotes
- alias in the select list
- alias in a join condition
- alias of a subquery stays inside
- new alias has no suggestions

## `scope.split`

Split statements around strings, comments and `DELIMITER`. A broken statement must not affect the next one.

- prd broken first statement
- start of the second statement
- cte ends with its statement
- semicolon in a string
- semicolon in a comment
- aliases of an earlier statement
- aliases of a later statement
- broken parentheses in the statement before
- broken statement after
- delimiter
- error in the second statement

## `scope.no-from`

With no `FROM` yet, offer columns from the current schema, each labelled with its table. Accepting one inserts only the column name.

- no from
- no from with a name in several tables
- no from leaves out other schemas
- no from and no current schema
- columns without from in alphabetical order

## `scope.quoting`

Add backticks for reserved words and unusual names.

- prd reserved table name
- typed letters after a backtick
- typed letters between backticks
- quoted qualifier
- reserved table name after a schema
- quoted schema
- schema that needs quotes
- condition with a quoted alias
- insert all columns with quotes
- expand star with odd names
- derived table with an unnamed expression
- alias that needs quotes
- reserved column name
- name with a space
- name that starts with a digit
- name with a backtick
- name with letters outside ascii
- table name with a space
- ordinary keyword as a name
- reserved in newer servers only
- reserved since 8.4
- not yet reserved in 8.4
- reserved since 9
- name that needs quotes gives no inline text

## `scope.version`

Reserved words follow the connected server's version (CMP-7).

- reserved in newer servers only
- reserved since 8.4
- not yet reserved in 8.4
- reserved since 9

## `scope.name-case`

Respect the server's `lower_case_table_names`.

- table names that differ in case
- the other table that differs in case
- wrong case on a server that minds
- wrong case on a server that does not
- alias in the wrong case on a server that minds
- alias in the wrong case on a server that does not
- names typed in capitals on a server that minds
- wrong case is an error on a server that minds
- wrong case is fine on a server that does not

## `scope.sql-mode`

Respect the server's `sql_mode`.

- double quoted string
- ansi quotes make a name
- completion inside ansi quotes
- backslash is ordinary
- backslash escapes
- name in ansi quotes

## `scope.qualify`

Qualify a column with its alias when its name exists in more than one source in scope.

- update several tables
- expand star over a join
- column in two tables
- column in two tables without aliases
- column in an inner and an outer table
- column in a table and a derived table

## `scope.loading`

Use what has loaded so far; a missing structure means unknown, not absent (CAT-4).

- tables before structure
- columns before structure
- join before structure
- condition before structure
- star before structure
- star over a table still loading
- one schema still loading
- named output of a table still loading
- nothing loaded
- keywords without a catalog

## `rank.fits`

1. Fits the grammar at the cursor.

- shortcut after a table
- keywords after a condition
- keywords after order by
- keywords after group by
- join offers no columns
- insert offers nothing but columns
- update set
- new alias has no suggestions
- tables do not fit in where
- columns do not fit in from
- columns do not fit in limit

## `rank.match`

2. Match quality: exact, prefix, word start (`cid` finds `customer_id`), then fuzzy.

- exact then prefix then word start then fuzzy
- exact table before a longer one
- word start
- word start with an underscore
- word start of a table
- later word
- fuzzy
- letters that do not match
- match before closeness
- match before foreign keys
- match before recent

## `rank.closeness`

3. Closeness: this query's scope, current schema, then other schemas.

- inner columns come before outer ones
- match before closeness
- ctes before the current schema
- current schema before others
- other schema when it is current
- columns outside the query are left out
- closeness before foreign keys after a comma
- closeness before recent

## `rank.foreign-key`

4. Foreign-key relationship to sources in scope.

- match before foreign keys
- linked tables first after a comma
- closeness before foreign keys after a comma
- foreign key before recent

## `rank.recent`

5. How recently the user accepted it.

- recent table
- most recent first
- recent column
- match before recent
- foreign key before recent
- closeness before recent
- recent name that does not match

## `rank.order`

6. Alphabetical, so the order is always the same. Columns and enum values keep their defined order (`DECISIONS.md` entry 29).

- prd select list
- from
- enum keeps its own order
- tables in alphabetical order
- columns in table order
- sources in query order
- columns without from in alphabetical order

## `rank.ignores-case`

Matching ignores case.

- typed in capitals
- column typed in capitals
- names typed in capitals on a server that minds

## `rank.limit`

Show at most 200 entries.

- at most 200 tables
- at most 200 columns

## `inline.condition`

Inline text for a foreign-key `ON` condition, only when there is one clear continuation.

- typed space after on leaves room for inline text
- two possible conditions
- condition for a self join
- condition before structure
- inline condition
- inline condition before more text
- inline condition on two columns
- inline condition for the third table
- no key means no inline text

## `inline.name`

Inline text for the rest of a name with a single match.

- inline table name
- inline column name
- inline qualified column
- two matches give no inline text
- finished name gives no inline text
- nothing typed gives no inline text
- name that needs quotes gives no inline text
- name in another schema gives no inline text
- other capitals give no inline text
- word start match gives no inline text
- middle of a word gives no inline text
- string gives no inline text

## `errors.unknown`

Underline unknown tables and columns.

- unknown table
- unknown table in another schema
- unknown column
- unknown qualified column
- unknown column in where
- two errors
- unknown column of a cte
- unknown column of a derived table
- unknown column in insert
- unknown column in update
- error in the second statement
- wrong case is an error on a server that minds
- known column of a loaded table beside one still loading

## `errors.loading`

Only when that schema's structure has fully loaded.

- known column of a loaded table beside one still loading
- unknown table while loading
- unknown column while loading
- column that may belong to a table still loading
- star of a table still loading
- no catalog

## `errors.unsure`

When unsure, show nothing: a false error is worse than a missed one.

- wrong case is fine on a server that does not
- no current schema
- schema that is not visible
- system schema
- correct query
- column names in other capitals
- correlated names
- recursive cte
- no from yet
- broken statement
- words inside functions
- strings and variables
- stored function
- named window
- index hint
- json table
- row alias in insert
- dual
- table that is being created
- temporary table
- drop if exists
- name in ansi quotes

## `postgres.names`

Unquoted names are read in small letters, and names with capitals get quotes

- pg names are folded
- pg quoted names are not folded
- pg capitals get quotes
- pg an open quote
- pg reserved table
- pg expand a star

## `postgres.path`

Tables of `public` and `pg_catalog` need no schema, unless another table hides them

- pg tables of public need no schema
- pg a hidden table of public needs its schema
- pg other schemas need a name
- pg columns of a table in public
- pg columns of a system table
- pg functions of public

## `postgres.grammar`

What only PostgreSQL has: `RETURNING`, `ON CONFLICT`, `excluded`, casts, `DISTINCT ON`, `USING` in a `DELETE`

- pg columns of an alias
- pg join condition
- pg returning of an update
- pg returning of an insert
- pg returning is offered
- pg returning of a cte
- pg excluded
- pg conflict column
- pg on conflict is offered
- pg insert columns
- pg only the target can be set
- pg columns after the tables of an update
- pg delete using
- pg allowed values
- pg types after a cast
- pg after a cast
- pg distinct on
- pg values as a table
- pg names for a function's columns
- pg some columns get new names
- pg names of columns without an alias
- pg text after dollar quotes
- pg nothing inside dollar quotes
- pg ilike
- pg merge

## `postgres.functions`

Built-in functions follow the server's own list

- pg functions come from the server
- pg functions without a catalog
- pg an old server has no jsonb_set
- pg functions in small letters
- pg own functions
- pg functions of public

## `postgres.errors`

Only names that certainly do not exist are underlined

- pg an unknown column
- pg an unknown table
- pg a table elsewhere may be on the search path
- pg names that are no columns
- pg correct queries
- pg a changed search path
- pg an error in returning
