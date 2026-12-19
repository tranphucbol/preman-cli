/**
 * A SQL request's query (record 131): CodeMirror's SQL grammar with the `{{token}}` paint, the
 * variable completions and the unresolved-name underline the JSON body has.
 *
 * Unlike the JSON body nothing is masked before the grammar runs: a token in SQL stands where a
 * name, a value or a part of a string goes, and the SQL grammar reads `{{` as punctuation without
 * losing its place, so the statement around a token keeps its colours.
 */
import { sql, MySQL, PostgreSQL, SQLite, StandardSQL, type SQLDialect } from "@codemirror/lang-sql";
import { linter } from "@codemirror/lint";
import { type Extension, Prec, type StateField } from "@codemirror/state";

import {
  tokenPainter,
  unresolvedDiagnostics,
  variableSource,
  variablesField,
  type UnresolvedNames,
} from "./template.js";

/** The dialect a request's connection names, read off its url scheme by the page. */
export type SqlDialectName = "mysql" | "postgres" | "sqlite" | "standard";

const DIALECTS: Record<SqlDialectName, SQLDialect> = {
  mysql: MySQL,
  postgres: PostgreSQL,
  sqlite: SQLite,
  standard: StandardSQL,
};

export function sqlTemplate(unresolved?: StateField<UnresolvedNames>, dialect: SqlDialectName = "standard"): Extension {
  const language = sql({ dialect: DIALECTS[dialect], upperCaseKeywords: true });
  const lint =
    unresolved === undefined
      ? []
      : [unresolved, linter((view) => unresolvedDiagnostics(view.state.doc.toString(), view.state.field(unresolved)))];
  return [
    language,
    language.language.data.of({ autocomplete: variableSource }),
    variablesField,
    Prec.highest(tokenPainter),
    ...lint,
  ];
}
