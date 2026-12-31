use crate::models::{ProgressSnapshot, ProgressStage, ProgressStatus, StageStatus};

pub struct ProgressTracker<'a> {
    pub snapshot: ProgressSnapshot,
    emit: &'a mut dyn FnMut(ProgressSnapshot),
}

impl<'a> ProgressTracker<'a> {
    pub fn new(
        operation_id: &str,
        kind: &str,
        title: &str,
        plan: &[(&str, &str)],
        emit: &'a mut dyn FnMut(ProgressSnapshot),
    ) -> Self {
        let stages = plan
            .iter()
            .map(|(id, label)| ProgressStage {
                id: (*id).to_string(),
                label: (*label).to_string(),
                status: StageStatus::Pending,
                detail: None,
            })
            .collect();
        let snapshot = ProgressSnapshot {
            operation_id: operation_id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            stages,
            status: ProgressStatus::Running,
            message: None,
        };
        Self { snapshot, emit }
    }

    fn emit(&mut self) {
        (self.emit)(self.snapshot.clone());
    }

    pub fn initial(&mut self) {
        self.emit();
    }

    pub fn start(&mut self, index: usize, detail: impl Into<Option<String>>) {
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.status = StageStatus::Running;
            stage.detail = detail.into();
        }
        self.snapshot.status = ProgressStatus::Running;
        self.emit();
    }

    pub fn update(&mut self, index: usize, detail: impl Into<String>) {
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.detail = Some(detail.into());
        }
        self.emit();
    }

    pub fn done(&mut self, index: usize, detail: impl Into<Option<String>>) {
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.status = StageStatus::Done;
            stage.detail = detail.into();
        }
        self.emit();
    }

    pub fn warn_done(&mut self, index: usize, detail: impl Into<String>) {
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.status = StageStatus::Warning;
            stage.detail = Some(detail.into());
        }
        self.emit();
    }

    pub fn skip(&mut self, index: usize, detail: impl Into<Option<String>>) {
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.status = StageStatus::Skipped;
            stage.detail = detail.into();
        }
        self.emit();
    }

    pub fn fail(&mut self, index: usize, detail: impl Into<String>) {
        let detail = detail.into();
        if let Some(stage) = self.snapshot.stages.get_mut(index) {
            stage.status = StageStatus::Error;
            stage.detail = Some(detail.clone());
        }
        self.snapshot.status = ProgressStatus::Error;
        self.snapshot.message = Some(detail);
        self.emit();
    }

    pub fn fail_note(&mut self, detail: impl Into<String>) {
        let detail = detail.into();
        self.snapshot.status = ProgressStatus::Error;
        self.snapshot.message = Some(detail);
        self.emit();
    }

    pub fn finish_ok(&mut self, message: impl Into<Option<String>>) {
        for stage in &mut self.snapshot.stages {
            if stage.status == StageStatus::Running {
                stage.status = StageStatus::Done;
            }
        }
        self.snapshot.status = ProgressStatus::Done;
        self.snapshot.message = message.into();
        self.emit();
    }
}
