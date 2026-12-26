//! What the parser finds. Blocks refer to each other by number.

use std::borrow::Cow;

use crate::Span;

pub(in crate::query) type BlockId = usize;
pub(in crate::query) type QueryId = usize;
pub(in crate::query) type CteId = usize;

/// A name as the server reads it, without quotes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::query) struct Name<'a> {
    pub text: Cow<'a, str>,
    pub span: Span,
}

/// A run of a block's sources. The end may lie past the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::query) struct Sources {
    pub from: usize,
    pub to: usize,
}

impl Sources {
    pub const ALL: Self = Self { from: 0, to: usize::MAX };
}

/// A block, and which of its sources can be used from some place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::query) struct View {
    pub block: BlockId,
    pub sees: Sources,
}

/// What a place in the text can refer to.
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::query) struct Env {
    pub view: Option<View>,
    /// The nearest CTE. The others follow from [`Cte::before`].
    pub ctes: Option<CteId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::query) enum BlockKind {
    Select,
    /// `ORDER BY` and the like after a `UNION` or parentheses. Sees only the
    /// output columns of this query.
    Tail(QueryId),
    Insert,
    Update,
    Delete,
}

/// A `SELECT` or another statement with tables of its own.
#[derive(Debug)]
pub(in crate::query) struct Block<'a> {
    pub kind: BlockKind,
    /// The surrounding block, if this one can refer to it.
    pub outer: Option<View>,
    pub items: Vec<Item<'a>>,
    pub sources: Vec<Source<'a>>,
    /// Joins that turn two columns into one, in the order they apply.
    pub merges: Vec<Merge<'a>>,
    /// The columns an `INSERT` lists, without the one at the cursor.
    pub listed: Vec<Name<'a>>,
}

/// An entry of the select list.
#[derive(Debug)]
pub(in crate::query) enum Item<'a> {
    /// `*` or `t.*`.
    Star(Vec<Name<'a>>),
    Value {
        /// What the column is called in the result.
        name: Cow<'a, str>,
        /// The name was given with an alias.
        aliased: bool,
        /// Where the name is introduced: the alias, or what stands there instead.
        span: Span,
        /// The column, if the entry is nothing else.
        column: Option<Vec<Name<'a>>>,
    },
}

/// A table in `FROM`, or the target of a change.
#[derive(Debug)]
pub(in crate::query) struct Source<'a> {
    pub origin: Origin<'a>,
    pub alias: Option<Name<'a>>,
    /// New column names, as in `x (a, b)`.
    pub columns: Vec<Name<'a>>,
    /// The CTEs that can be meant. None for the target of a change.
    pub ctes: Option<CteId>,
}

#[derive(Debug)]
pub(in crate::query) enum Origin<'a> {
    /// `table` or `schema.table`.
    Table(Vec<Name<'a>>),
    Derived(QueryId),
    /// `JSON_TABLE(…)`. Its columns are not worked out.
    Function,
    /// The new row in `INSERT … VALUES (…) AS row`.
    NewRow,
    /// The row that `ON CONFLICT` calls `excluded`.
    Excluded,
}

#[derive(Debug)]
pub(in crate::query) struct Merge<'a> {
    pub left: Sources,
    pub right: Sources,
    /// From `USING`. None for `NATURAL`: every common column.
    pub columns: Option<Vec<Name<'a>>>,
}

/// One or more selects joined by `UNION` and the like.
#[derive(Debug, Default)]
pub(in crate::query) struct Query {
    /// The first select, which names the columns.
    pub first: Option<Term>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::query) enum Term {
    Block(BlockId),
    Query(QueryId),
}

#[derive(Debug)]
pub(in crate::query) struct Cte<'a> {
    pub name: Name<'a>,
    pub columns: Vec<Name<'a>>,
    pub query: Option<QueryId>,
    /// The next one to look at: an earlier one, or one of a surrounding query.
    pub before: Option<CteId>,
}

/// Something to work out, in an order where each needs only earlier ones.
#[derive(Clone, Copy, Debug)]
pub(in crate::query) enum Step {
    Source(BlockId, usize),
    Output(BlockId),
}

/// A column written in an expression.
#[derive(Debug)]
pub(in crate::query) struct ColumnName<'a> {
    /// One to three names.
    pub names: Vec<Name<'a>>,
    pub env: Env,
    pub clause: Clause,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::query) enum Clause {
    Select,
    /// Arguments of a table function.
    From,
    /// The right side of the join starts at this source.
    On {
        right: usize,
    },
    Where,
    GroupBy,
    Having,
    Window,
    OrderBy,
    Limit,
    /// The new value of a column.
    Set,
    Values,
    /// A statement without tables, such as `CALL` or `DO`.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::query) enum TableUse {
    From,
    Join,
    /// Named by a statement that needs a real table, not a CTE.
    Target,
}

/// What fits at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::query) enum Position<'a> {
    /// In a string, comment, number or variable.
    Nothing,
    /// A name the user makes up, such as an alias.
    NewName,
    /// The statement is past the limits in CMP-2.
    TooLarge,
    /// A place this parser knows nothing about.
    Unknown,
    StatementStart,
    /// `SELECT` and the like, as in `EXISTS (`.
    QueryStart,
    /// After the CTEs.
    MainStatement,
    /// After a query in parentheses.
    AfterQuery,
    Table {
        usage: TableUse,
        /// `SELECT` fits too.
        or_query: bool,
    },
    AfterTable {
        aliased: bool,
        /// `ON` or `USING` is still missing.
        awaits_condition: bool,
    },
    /// After `LEFT`, `NATURAL` and the like.
    JoinWord,
    /// After `GROUP` or `ORDER`.
    By,
    /// A column, function or other start of an expression.
    Value {
        clause: Clause,
        /// Nothing comes before it in the clause.
        first: bool,
        /// The column it is compared with or assigned to.
        compared: Option<Vec<Name<'a>>>,
        or_query: bool,
    },
    /// An operator, or whatever follows the clause.
    AfterValue(Clause),
    /// Only what follows the clause, as after an alias or `DESC`.
    AfterItem(Clause),
    /// Right after the `*` of a select list.
    Star,
    /// In the column list of an `INSERT`.
    InsertColumn,
    /// `VALUES`, `SET` or a query.
    InsertSource,
    /// Left of `=` in `SET`.
    AssignedColumn,
    /// In `USING (`. The number is that of the merge.
    UsingColumn(usize),
    /// The tables to delete from, by alias, or `FROM`.
    DeleteTarget,
    Schema,
    Routine,
    /// After `::`.
    Type,
}

#[derive(Debug)]
pub(in crate::query) struct Cursor<'a> {
    pub position: Position<'a>,
    /// The names before the last dot.
    pub qualifier: Vec<Name<'a>>,
    pub env: Env,
}

/// The name that a definition is wanted for, where it is used.
#[derive(Debug)]
pub(in crate::query) struct Asked<'a> {
    pub position: Position<'a>,
    /// All of its parts, as in `schema.table.column`.
    pub names: Vec<Name<'a>>,
    /// Which part is meant.
    pub at: usize,
    /// The token behind the last part.
    pub next: &'a str,
    pub env: Env,
}

#[derive(Debug, Default)]
pub(in crate::query) struct Tree<'a> {
    pub blocks: Vec<Block<'a>>,
    pub queries: Vec<Query>,
    pub ctes: Vec<Cte<'a>>,
    pub steps: Vec<Step>,
    pub names: Vec<ColumnName<'a>>,
    /// Tokens skipped because they fit nowhere.
    pub gaps: usize,
    /// None if the parser never reached the cursor.
    pub cursor: Option<Cursor<'a>>,
    /// None if [`super::Input::asked`] is no name that refers to something.
    pub asked: Option<Asked<'a>>,
}

impl<'a> Tree<'a> {
    /// The select that names a query's columns.
    pub fn first_block(&self, mut query: QueryId) -> Option<BlockId> {
        loop {
            match self.queries.get(query)?.first? {
                Term::Block(block) => return Some(block),
                Term::Query(inner) => query = inner,
            }
        }
    }

    /// A CTE and those behind it.
    pub fn ctes_from(&self, nearest: Option<CteId>) -> impl Iterator<Item = (CteId, &Cte<'a>)> {
        std::iter::successors(nearest, |&id| self.ctes[id].before).map(|id| (id, &self.ctes[id]))
    }
}
