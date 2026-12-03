//! Global find's rules apart from any view and any clock: the autocomplete at the caret, the MiniCalendar's dates and
//! the pills that show how a query parses.

pub mod calendar;
pub mod complete;
pub mod pills;

#[cfg(test)]
mod tests;
