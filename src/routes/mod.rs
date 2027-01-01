/*
 * Module declaration for the routes.
 *
 * Contains the download route, which handles the download request.
 * Contains the files route, which handles file serving.
 * Contains the health route, which handles health checks.
 * Contains the page route, which serves the HTML download page.
 * Contains browser session endpoints and the optional API authentication layer.
 */
pub mod download;
pub mod files;
pub mod health;
pub mod jobs;
pub mod page;
pub mod session;
