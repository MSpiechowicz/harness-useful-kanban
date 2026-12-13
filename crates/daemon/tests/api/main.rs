//! The daemon's HTTP surface, driven in process through [`harness_useful_kanban::app`].

mod activity;
mod attachments;
mod auth;
mod autopilot;
mod data;
mod events;
mod forge;
mod forge_gitea;
mod forge_github;
mod forge_gitlab;
mod job_events;
mod jobs;
mod mcp;
mod project;
mod projects;
mod queue;
mod runner;
mod squad;
mod support;
mod tickets;
mod users;
mod web;
mod webhooks;
