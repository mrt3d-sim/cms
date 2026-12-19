//! Account events of `auth` from RabbitMQ: after one, older tokens of that account do not count. Without a broker the
//! ten minutes of a token are the limit.

use std::{sync::Arc, time::Duration};

use lapin::{
    Connection, ConnectionProperties, ExchangeKind,
    options::{BasicConsumeOptions, ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions},
    types::FieldTable,
    uri::AMQPUri,
};
use serde::Deserialize;
use tokio::time::sleep;
use tokio_stream::StreamExt;

use super::Auth;

const EXCHANGE: &str = "mrt3d.auth";
const KEYS: &str = "user.*";
const RETRY: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Event {
    user_id: String,
    security_version: i32,
}

/// Runs as long as the process, and connects again when the broker comes back.
pub async fn listen(broker: AMQPUri, auth: Arc<Auth>) {
    let mut down = false;
    loop {
        let error = match consume(&broker, &auth, &mut down).await {
            Ok(()) => "the connection was closed".to_owned(),
            Err(error) => error.to_string(),
        };
        // Once, and not every few seconds.
        if !down {
            tracing::warn!(error, "no account events: RabbitMQ does not answer");
        }
        down = true;
        sleep(RETRY).await;
    }
}

async fn consume(broker: &AMQPUri, auth: &Auth, down: &mut bool) -> Result<(), lapin::Error> {
    let name = ConnectionProperties::default().with_connection_name("cms".into());
    let connection = Connection::connect_uri(broker.clone(), name).await?;
    let channel = connection.create_channel().await?;
    let durable = ExchangeDeclareOptions {
        durable: true,
        ..Default::default()
    };
    let none = FieldTable::default;
    channel
        .exchange_declare(EXCHANGE.into(), ExchangeKind::Topic, durable, none())
        .await?;
    // Of this process alone: what is sent while it is away is lost, and it has no floors then either.
    let own = QueueDeclareOptions {
        exclusive: true,
        auto_delete: true,
        ..Default::default()
    };
    let queue = channel.queue_declare("".into(), own, none()).await?;
    let queue = queue.name().clone();
    let bind = QueueBindOptions::default();
    channel
        .queue_bind(queue.clone(), EXCHANGE.into(), KEYS.into(), bind, none())
        .await?;
    let no_ack = BasicConsumeOptions {
        no_ack: true,
        ..Default::default()
    };
    let mut events = channel
        .basic_consume(queue, "cms".into(), no_ack, none())
        .await?;
    tracing::info!("listening for account events");
    *down = false;
    while let Some(event) = events.next().await {
        match serde_json::from_slice::<Event>(&event?.data) {
            Ok(event) => auth
                .tokens
                .raise_floor(&event.user_id, event.security_version),
            Err(error) => tracing::warn!(%error, "an account event that cannot be read"),
        }
    }
    Ok(())
}
