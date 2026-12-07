//! The daemon's HTTP surface, driven in process through [`harness_useful_kanban::app`].

mod activity;
mod auth;
mod events;
mod job_events;
mod jobs;
mod mcp;
mod runner;
mod support;
mod tickets;
mod web;
