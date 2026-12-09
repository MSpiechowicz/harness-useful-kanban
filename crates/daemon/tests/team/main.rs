//! The team database (the "team databases" item of docs/backlog.md, design 12): the board store on a remote
//! team database. Each backend's tests run against a real server when its `HARNESS_KANBAN_TEAM_*` URL is set
//! (CI starts them on loopback); without it they skip.

mod libsql;
mod postgres;
