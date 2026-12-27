//! Structured logging (journald-friendly JSON on stdout) and optional OpenTelemetry trace export.

use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

use crate::config::TelemetryConfig;

/// Keeps the exporter alive; flushes on drop.
pub struct Guard {
    #[cfg(feature = "otel")]
    provider: Option<opentelemetry_sdk::trace::SdkTracerProvider>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(feature = "otel")]
        if let Some(p) = self.provider.take() {
            let _ = p.shutdown();
        }
    }
}

pub fn init(cfg: &TelemetryConfig) -> Result<Guard, String> {
    let filter =
        EnvFilter::try_new(&cfg.log_filter).map_err(|e| format!("telemetry.log_filter: {e}"))?;
    let registry = tracing_subscriber::registry().with(filter);
    let json = cfg.log_format == "json";
    let fmt_json = json.then(|| {
        tracing_subscriber::fmt::layer()
            .json()
            .with_current_span(false)
            .with_target(true)
    });
    let fmt_text = (!json).then(|| tracing_subscriber::fmt::layer().with_target(true));

    #[cfg(feature = "otel")]
    {
        if let Some(endpoint) = &cfg.otlp_endpoint {
            use opentelemetry::trace::TracerProvider as _;
            use opentelemetry_otlp::{SpanExporter, WithExportConfig};
            let exporter = SpanExporter::builder()
                .with_http()
                .with_endpoint(format!("{}/v1/traces", endpoint.trim_end_matches('/')))
                .build()
                .map_err(|e| format!("otlp exporter: {e}"))?;
            let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
                .with_batch_exporter(exporter)
                .with_resource(
                    opentelemetry_sdk::Resource::builder()
                        .with_service_name(cfg.service_name.clone())
                        .build(),
                )
                .build();
            let tracer = provider.tracer("voxloom");
            registry
                .with(fmt_json)
                .with(fmt_text)
                .with(tracing_opentelemetry::layer().with_tracer(tracer))
                .try_init()
                .map_err(|e| e.to_string())?;
            return Ok(Guard {
                provider: Some(provider),
            });
        }
        registry
            .with(fmt_json)
            .with(fmt_text)
            .try_init()
            .map_err(|e| e.to_string())?;
        Ok(Guard { provider: None })
    }
    #[cfg(not(feature = "otel"))]
    {
        if cfg.otlp_endpoint.is_some() {
            return Err(
                "telemetry.otlp_endpoint is set but this build lacks the `otel` feature".into(),
            );
        }
        registry
            .with(fmt_json)
            .with(fmt_text)
            .try_init()
            .map_err(|e| e.to_string())?;
        Ok(Guard {})
    }
}
