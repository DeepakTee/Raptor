#!/usr/bin/env bash
# Writes the built-in metadata of MySQL's own schemas, one file per version, from
# the servers in the test lab. Run it when a new version is supported:
#
#   testlab/lab.sh up && scripts/system-schemas.sh
#
# The format, read by crates/db/src/mysql/system/mod.rs:
#
#   # schema
#   T table            then one line per column:  <space>name<tab>type, `?` if nullable
#   V view             the same
#   P procedure        then one line per parameter:  <space>MODE name<tab>type
#   F function<tab>return type        the same
set -euo pipefail
cd "$(dirname "$0")/.."
for version in 80 84 97; do
    file=crates/db/src/mysql/system/$version.txt
    run() { testlab/lab.sh mysql "mysql$version" "$1" | tail -n +2; }
    schemas="('information_schema','mysql','performance_schema','sys')"
    {
        run "SELECT 'C', TABLE_SCHEMA, TABLE_NAME, TABLE_TYPE LIKE '%VIEW' AND TABLE_SCHEMA <> 'information_schema',
                COLUMN_NAME, CONCAT(COLUMN_TYPE, IF(IS_NULLABLE = 'YES', '?', ''))
             FROM information_schema.COLUMNS JOIN information_schema.TABLES USING (TABLE_SCHEMA, TABLE_NAME)
             WHERE TABLE_SCHEMA IN $schemas
             ORDER BY TABLE_SCHEMA, TABLE_NAME, ORDINAL_POSITION"
        run "SELECT 'R', ROUTINE_SCHEMA, ROUTINE_NAME, r.ROUTINE_TYPE, IFNULL(ORDINAL_POSITION, ''),
                IFNULL(PARAMETER_MODE, ''), IFNULL(PARAMETER_NAME, ''), IFNULL(p.DTD_IDENTIFIER, '')
             FROM information_schema.ROUTINES r LEFT JOIN information_schema.PARAMETERS p
               ON SPECIFIC_SCHEMA = ROUTINE_SCHEMA AND p.SPECIFIC_NAME = r.SPECIFIC_NAME
               AND p.ROUTINE_TYPE = r.ROUTINE_TYPE
             WHERE ROUTINE_SCHEMA IN $schemas
             ORDER BY ROUTINE_SCHEMA, r.ROUTINE_TYPE, ROUTINE_NAME, ORDINAL_POSITION"
    } | python3 -c '
import collections, sys
schemas = collections.defaultdict(list)
last = None
for line in sys.stdin:
    kind, schema, name, *rest = line.rstrip("\n").split("\t")
    out = schemas[schema]
    if kind == "C":
        view, column, type_name = rest
        if last != (kind, schema, name):
            out.append(("V " if view == "1" else "T ") + name)
        out.append(f" {column}\t{type_name}")
    else:
        kind_of, position, mode, parameter, type_name = rest
        if last != (kind_of, schema, name):
            out.append(f"F {name}\t{type_name}" if kind_of == "FUNCTION" else f"P {name}")
        if position not in ("", "0"):
            out.append(f" {mode} {parameter}\t{type_name}")
        kind = kind_of
    last = (kind, schema, name)
for schema in sorted(schemas):
    print("# " + schema, *schemas[schema], sep="\n")
' >"$file"
    echo "$file: $(wc -l <"$file") lines"
done
