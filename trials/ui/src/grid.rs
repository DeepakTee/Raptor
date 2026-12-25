use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;

/// Generated rows; each cell is formatted when drawn, as RES-1 asks.
pub struct Rows {
    count: usize,
    columns: Vec<Column>,
}

impl Rows {
    pub fn new(count: usize) -> Self {
        let columns = [
            "id",
            "customer",
            "email",
            "status",
            "total",
            "created_at",
            "note",
            "hash",
        ]
        .into_iter()
        .map(|name| Column::new(name, name).width(px(150.)))
        .collect();
        Self { count, columns }
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.count
    }

    fn column(&self, ix: usize, _: &App) -> Column {
        self.columns[ix].clone()
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        match col {
            0 => format!("{row}"),
            1 => format!("Example {}", row % 997),
            2 => format!("user{row}@example.com"),
            3 => ["new", "paid", "sent"][row % 3].to_string(),
            4 => format!("{}.{:02}", row * 7 % 10_000, row % 100),
            5 => format!("2026-12-{:02} 10:{:02}:00", row % 28 + 1, row % 60),
            6 => format!("note for row {row}"),
            _ => format!("{:016x}", (row as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)),
        }
    }
}
