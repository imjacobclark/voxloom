//! Durable, independently inspectable execution steps. Never serialize credentials.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use voxloom_core::domain::workflow::JobId;
use voxloom_core::{
    domain::media::PublishedMedia,
    errors::StageError,
    ports::{MediaGenerator, MediaPublisher, StageContext},
};

pub struct Step {
    path: PathBuf,
    value: Value,
}

pub fn root(work: &Path) -> PathBuf {
    work.join(".pipeline-traces")
}

impl Step {
    pub fn start(
        work: &Path,
        job: impl ToString,
        stage: &str,
        model: Option<&str>,
        input: Value,
    ) -> Self {
        let id = JobId::new().to_string();
        let path = root(work).join(job.to_string()).join(format!("{id}.json"));
        let step = Self {
            path,
            value: json!({"id":id,"stage":stage,"status":"running","model":model,"input":input,"started_at":chrono::Utc::now()}),
        };
        step.persist();
        step
    }
    fn persist(&self) {
        let result = (|| -> std::io::Result<()> {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let temp = self.path.with_extension("partial");
            std::fs::write(&temp, serde_json::to_vec(&self.value)?)?;
            std::fs::rename(temp, &self.path)
        })();
        if let Err(e) = result {
            tracing::warn!(error=%e,"pipeline trace could not be persisted");
        }
    }
    pub fn finish(mut self, output: Value) {
        self.value["output"] = output;
        self.complete("completed");
    }
    pub fn fail(mut self, reason: &str) {
        self.value["error"] = json!(reason);
        self.complete("failed");
    }
    fn complete(&mut self, status: &str) {
        self.value["status"] = json!(status);
        self.value["finished_at"] = json!(chrono::Utc::now());
        self.persist();
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        if self.value["status"] == "running" {
            self.complete("interrupted");
        }
    }
}

pub struct TracedGenerator {
    pub inner: Arc<dyn MediaGenerator>,
    pub work: PathBuf,
}

#[async_trait::async_trait]
impl MediaGenerator for TracedGenerator {
    async fn extract(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let step = Step::start(
            &self.work,
            ctx.job.id,
            "Extract source",
            None,
            json!({"title":ctx.book.title.as_str(),"attempt":ctx.job.attempt}),
        );
        let result = self.inner.extract(ctx).await;
        if let Err(e) = &result {
            step.fail(&e.message);
        } else {
            step.finish(json!({"extracted":true}));
        }
        result
    }
    async fn generate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let job = ctx.job.id;
        let step = Step::start(
            &self.work,
            job,
            "Generate",
            None,
            json!({"kind":ctx.job.kind.as_str(),"profile":ctx.profile.id.to_string(),"attempt":ctx.job.attempt}),
        );
        let result = self.inner.generate(ctx).await;
        let directory = self.work.join(job.to_string());
        if let Some(report) = std::fs::read(directory.join("audiobook-quality.json"))
            .ok()
            .and_then(|raw| serde_json::from_slice::<Vec<Value>>(&raw).ok())
        {
            for chapter in report {
                Step::start(&self.work, job,
                    &format!("Audiobook chapter {} transcript verification", chapter["chapter"]),
                    Some("Speech verification"), Value::Null).finish(chapter);
            }
        }
        if let Err(e) = &result {
            step.fail(&e.message);
        } else {
            let mastering = std::fs::read(directory.join("mastering.json"))
                .ok()
                .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok());
            if let Some(report) = mastering {
                Step::start(
                    &self.work,
                    job,
                    "Audiobook mastering",
                    Some("FFmpeg"),
                    Value::Null,
                )
                .finish(report);
            }
            step.finish(json!({"generated":true}));
        }
        result
    }
    async fn validate(&self, ctx: StageContext<'_>) -> Result<(), StageError> {
        let job = ctx.job.id;
        let step = Step::start(&self.work, job, "Validate output", None, Value::Null);
        let result = self.inner.validate(ctx).await;
        if let Err(e) = &result {
            step.fail(&e.message);
        } else {
            step.finish(json!({"validated":true}));
        }
        result
    }
}

pub struct TracedPublisher {
    pub inner: Arc<dyn MediaPublisher>,
    pub work: PathBuf,
}
#[async_trait::async_trait]
impl MediaPublisher for TracedPublisher {
    fn name(&self) -> &str {
        self.inner.name()
    }
    async fn publish(&self, ctx: StageContext<'_>) -> Result<PublishedMedia, StageError> {
        let step = Step::start(
            &self.work,
            ctx.job.id,
            "Publish recording",
            Some(self.name()),
            json!({"title":ctx.book.title.as_str()}),
        );
        let result = self.inner.publish(ctx).await;
        match &result {
            Ok(media) => step.finish(json!(media)),
            Err(e) => step.fail(&e.message),
        }
        result
    }
}
