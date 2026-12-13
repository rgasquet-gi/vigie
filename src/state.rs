// SPDX-License-Identifier: Apache-2.0

use std::sync::Arc;

use crate::{config::Config, mailer::Mailer};

#[derive(Clone)]
pub struct AppState {
    pub pool: deadpool_postgres::Pool,
    pub config: Arc<Config>,
    pub mailer: Arc<Mailer>,
}
