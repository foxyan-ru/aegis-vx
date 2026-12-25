use std::path::Path;

use anyhow::{Context, Result};
use http::uri::PathAndQuery;
use hyper_util::rt::TokioIo;
use tonic::client::Grpc;
use tonic::transport::{Channel, Endpoint, Uri};
use tonic_prost::ProstCodec;
use tower::service_fn;

const WHO_IS_PATH: &str = "/virtax.cluster.Hosted/WhoIs";
const PLACEHOLDER_ENDPOINT: &str = "http://[::]:50051";

#[derive(Clone, PartialEq, Eq, prost::Message)]
struct WhoIsRequest {
    #[prost(string, tag = "1")]
    address: String,
}

/// The fields of `virtax.cluster.Placed` the trigger needs; prost ignores the rest.
#[derive(Clone, PartialEq, Eq, prost::Message)]
struct Placed {
    #[prost(string, tag = "1")]
    id: String,
}

/// Looks up which machine on this worker owns a caller address.
#[async_trait::async_trait]
pub trait WhoIsLookup: Send + Sync {
    /// Returns `Ok(None)` when no machine on the worker has the address.
    async fn machine_for(&self, address: &str) -> std::result::Result<Option<String>, String>;
}

/// gRPC client for the worker socket's `virtax.cluster.Hosted/WhoIs`.
pub struct GrpcWhoIs {
    channel: Channel,
}

impl GrpcWhoIs {
    pub fn connect(worker_socket: &Path) -> Result<Self> {
        let worker_socket = worker_socket.to_path_buf();
        let channel = Endpoint::try_from(PLACEHOLDER_ENDPOINT)
            .context("building the WhoIs endpoint")?
            .connect_with_connector_lazy(service_fn(move |_: Uri| {
                let worker_socket = worker_socket.clone();
                async move {
                    let stream = tokio::net::UnixStream::connect(worker_socket).await?;
                    Ok::<_, std::io::Error>(TokioIo::new(stream))
                }
            }));
        Ok(Self { channel })
    }
}

#[async_trait::async_trait]
impl WhoIsLookup for GrpcWhoIs {
    async fn machine_for(&self, address: &str) -> std::result::Result<Option<String>, String> {
        let mut client = Grpc::new(self.channel.clone());
        client
            .ready()
            .await
            .map_err(|error| format!("WhoIs channel not ready: {error}"))?;
        let request = tonic::Request::new(WhoIsRequest {
            address: address.to_string(),
        });
        let path = PathAndQuery::from_static(WHO_IS_PATH);
        let answer = client
            .unary::<WhoIsRequest, Placed, _>(
                request,
                path,
                ProstCodec::<WhoIsRequest, Placed>::default(),
            )
            .await;
        match answer {
            Ok(response) => {
                let placed = response.into_inner();
                if placed.id.is_empty() {
                    return Err("WhoIs returned an empty machine id".to_string());
                }
                Ok(Some(placed.id))
            }
            Err(status) if status.code() == tonic::Code::NotFound => Ok(None),
            Err(status) => Err(format!(
                "WhoIs failed with {:?}: {}",
                status.code(),
                status.message()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message as _;

    #[test]
    fn encodes_address_as_field_one() {
        let bytes = WhoIsRequest {
            address: "10.64.0.2".to_string(),
        }
        .encode_to_vec();
        assert_eq!(bytes[0], 0x0a);
        assert_eq!(bytes[1] as usize, "10.64.0.2".len());
        assert_eq!(&bytes[2..], b"10.64.0.2".as_slice());
    }

    #[test]
    fn decodes_placed_id_and_ignores_other_fields() {
        let mut bytes = Vec::new();
        bytes.push(0x0a);
        bytes.push(8);
        bytes.extend_from_slice(b"mch_test");
        bytes.extend_from_slice(&[0x12, 0x03, 0x08, 0x01, 0x02]);
        bytes.extend_from_slice(&[0x52, 0x03, b'w', b'e', b'b']);

        let placed = Placed::decode(&bytes[..]).unwrap();
        assert_eq!(placed.id, "mch_test");
    }

    #[tokio::test]
    async fn reports_a_missing_worker_socket() {
        let who_is =
            GrpcWhoIs::connect(Path::new("/nonexistent/aegis-vx-test-worker.sock")).unwrap();
        let error = who_is.machine_for("10.64.0.2").await.unwrap_err();
        assert!(error.contains("WhoIs"), "unexpected error: {error}");
    }
}
