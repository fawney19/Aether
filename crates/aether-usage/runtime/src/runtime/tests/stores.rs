use super::*;

#[async_trait]
impl UsageRecordWriter for NoRedisUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.records.lock().expect("records lock").push(record);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for NoRedisUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for NoRedisUsageStore {
    async fn enrich_usage_event(&self, event: &mut UsageEvent) -> Result<(), DataLayerError> {
        self.enrichment_calls.fetch_add(1, Ordering::AcqRel);
        if self
            .enrichment_failures
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                remaining.checked_sub(1)
            })
            .is_ok()
        {
            // Real enrichers may update part of the event before a lookup fails.
            event.data.total_cost_usd = Some(999.0);
            return Err(DataLayerError::TimedOut("test billing lookup".to_string()));
        }
        if let Some((listed, actual)) = self.enriched_costs {
            event.data.total_cost_usd = Some(listed);
            event.data.actual_total_cost_usd = Some(actual);
        }
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for NoRedisUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for NoRedisUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        false
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        None
    }
}

#[async_trait]
impl UsageRecordWriter for QueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.inner.upsert_usage_record(record).await
    }
}

#[async_trait]
impl UsageSettlementWriter for QueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for QueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for QueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for QueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for CloneQueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.records.lock().expect("records lock").push(record);
        Ok(None)
    }
}

#[async_trait]
impl UsageRecordWriter for BlockingNonBatchPendingStore {
    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let active = self.writes_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_writes_in_flight
            .fetch_max(active, Ordering::AcqRel);
        let permit = self
            .release_writes
            .acquire()
            .await
            .expect("blocking pending store semaphore should remain open");
        permit.forget();
        self.writes_in_flight.fetch_sub(1, Ordering::AcqRel);
        self.writes_completed.fetch_add(1, Ordering::AcqRel);
        Ok(None)
    }
}

#[async_trait]
impl UsageRecordWriter for AdmissionBlockedUsageStore {
    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let active = self.writes_in_flight.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_writes_in_flight
            .fetch_max(active, Ordering::AcqRel);
        let permit = self
            .release_writes
            .acquire()
            .await
            .expect("admission test semaphore should remain open");
        permit.forget();
        self.writes_in_flight.fetch_sub(1, Ordering::AcqRel);
        self.writes_completed.fetch_add(1, Ordering::AcqRel);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for AdmissionBlockedUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for AdmissionBlockedUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for AdmissionBlockedUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        false
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        None
    }
}

#[async_trait]
impl super::super::pending::PendingPersistenceItem for BlockingNonBatchPendingItem {
    fn request_id(&self) -> &str {
        &self.request_id
    }

    fn batch_identity(&self) -> Option<usize> {
        None
    }

    fn build_record(&self) -> Result<UpsertUsageRecord, DataLayerError> {
        Ok(self.record.clone())
    }

    fn retry_delay(&self, _attempts: u64) -> Duration {
        Duration::from_millis(1)
    }

    async fn write_batch(&self, records: Vec<UpsertUsageRecord>) -> Result<(), DataLayerError> {
        let _permit = self.record_gate.acquire().await;
        self.store.upsert_pending_usage_records(records).await
    }

    async fn complete_success(self: Box<Self>) {
        self.completed.fetch_add(1, Ordering::AcqRel);
    }

    fn complete_degraded(self: Box<Self>) {
        self.degraded.fetch_add(1, Ordering::AcqRel);
    }
}

#[async_trait]
impl UsageRecordWriter for BatchingQueueUsageStore {
    fn supports_first_byte_usage_batch(&self) -> bool {
        true
    }

    fn first_byte_usage_writer_identity(&self) -> Option<usize> {
        Some(Arc::as_ptr(&self.records) as usize)
    }

    fn supports_pending_usage_batch(&self) -> bool {
        true
    }

    fn pending_usage_writer_identity(&self) -> Option<usize> {
        Some(Arc::as_ptr(&self.records) as usize)
    }

    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.records.lock().expect("records lock").push(record);
        Ok(None)
    }

    async fn upsert_first_byte_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        self.records.lock().expect("records lock").extend(records);
        Ok(())
    }

    async fn upsert_pending_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        self.records.lock().expect("records lock").extend(records);
        Ok(())
    }
}

#[async_trait]
impl UsageRecordWriter for OrderedBatchUsageStore {
    fn supports_first_byte_usage_batch(&self) -> bool {
        true
    }

    fn first_byte_usage_writer_identity(&self) -> Option<usize> {
        Some(Arc::as_ptr(&self.records) as usize)
    }

    fn supports_pending_usage_batch(&self) -> bool {
        true
    }

    fn pending_usage_writer_identity(&self) -> Option<usize> {
        Some(Arc::as_ptr(&self.records) as usize)
    }

    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.records.lock().expect("records lock").push(record);
        Ok(None)
    }

    async fn upsert_first_byte_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        if self
            .remaining_first_byte_panics
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                (remaining > 0).then(|| remaining - 1)
            })
            .is_ok()
        {
            panic!("forced first-byte batch panic");
        }
        self.records.lock().expect("records lock").extend(records);
        Ok(())
    }

    async fn upsert_pending_usage_records(
        &self,
        records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        self.pending_batch_sizes
            .lock()
            .expect("pending batch sizes lock")
            .push(records.len());
        {
            let mut attempts = self.pending_attempts.lock().expect("pending attempts lock");
            for record in &records {
                *attempts.entry(record.request_id.clone()).or_default() += 1;
            }
        }
        if self
            .permanent_pending_failure_request_id
            .as_deref()
            .is_some_and(|request_id| records.iter().any(|record| record.request_id == request_id))
        {
            return Err(DataLayerError::Postgres(
                "forced permanent pending batch failure".to_string(),
            ));
        }
        if self
            .remaining_pending_panics
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                (remaining > 0).then(|| remaining - 1)
            })
            .is_ok()
        {
            panic!("forced pending batch panic");
        }
        if self
            .remaining_pending_failures
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                (remaining > 0).then(|| remaining - 1)
            })
            .is_ok()
        {
            return Err(DataLayerError::Postgres(
                "forced pending batch failure".to_string(),
            ));
        }
        self.records.lock().expect("records lock").extend(records);
        Ok(())
    }
}

#[async_trait]
impl UsageSettlementWriter for OrderedBatchUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for OrderedBatchUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for OrderedBatchUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageSettlementWriter for BatchingQueueUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for BatchingQueueUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for BatchingQueueUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageSettlementWriter for CloneQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for CloneQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for CloneQueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for CloneQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for PanicOncePolicyQueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.inner.upsert_usage_record(record).await
    }
}

#[async_trait]
impl UsageSettlementWriter for PanicOncePolicyQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for PanicOncePolicyQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl UsageRuntimeAccess for PanicOncePolicyQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.inner.queue))
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        self.policy_reads.fetch_add(1, Ordering::AcqRel);
        if self
            .remaining_policy_panics
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |remaining| {
                (remaining > 0).then(|| remaining - 1)
            })
            .is_ok()
        {
            panic!("forced body capture policy panic");
        }
        Ok(UsageBodyCapturePolicy::default())
    }
}

#[async_trait]
impl UsageRecordWriter for PanicOnceQueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        let should_panic = self
            .remaining_panics
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current > 0).then(|| current - 1)
            })
            .is_ok();
        if should_panic {
            panic!("forced usage writer panic");
        }
        self.inner.upsert_usage_record(record).await
    }
}

#[async_trait]
impl UsageSettlementWriter for PanicOnceQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for PanicOnceQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for PanicOnceQueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for PanicOnceQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.inner.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for EnrichmentCountingQueueStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.records.lock().expect("records lock").push(record);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for EnrichmentCountingQueueStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for EnrichmentCountingQueueStore {
    async fn enrich_usage_event(&self, event: &mut UsageEvent) -> Result<(), DataLayerError> {
        self.enrich_calls.fetch_add(1, Ordering::AcqRel);
        event.data.total_cost_usd = Some(0.123);
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for EnrichmentCountingQueueStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for EnrichmentCountingQueueStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for FailingWriteQueueConfiguredUsageStore {
    fn supports_first_byte_usage_batch(&self) -> bool {
        true
    }

    fn first_byte_usage_writer_identity(&self) -> Option<usize> {
        Some(Arc::as_ptr(&self.upsert_attempts) as usize)
    }

    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.upsert_attempts.fetch_add(1, Ordering::AcqRel);
        Err(DataLayerError::Postgres(
            "forced direct fallback write failure".to_string(),
        ))
    }

    async fn upsert_first_byte_usage_records(
        &self,
        _records: Vec<UpsertUsageRecord>,
    ) -> Result<(), DataLayerError> {
        self.upsert_attempts.fetch_add(1, Ordering::AcqRel);
        Err(DataLayerError::Postgres(
            "forced batch first-byte write failure".to_string(),
        ))
    }
}

#[async_trait]
impl UsageSettlementWriter for FailingWriteQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for FailingWriteQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for FailingWriteQueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for FailingWriteQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for QueueOnlyUsageStore {
    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.upsert_attempts.fetch_add(1, Ordering::AcqRel);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for QueueOnlyUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for QueueOnlyUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for QueueOnlyUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for QueueOnlyUsageStore {
    fn has_usage_writer(&self) -> bool {
        false
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for BlockingWriteQueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.write_started.notify_one();
        self.release_writes.notified().await;
        self.records.lock().expect("records lock").push(record);
        self.writes_completed.fetch_add(1, Ordering::AcqRel);
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for BlockingWriteQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for BlockingWriteQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for BlockingWriteQueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

impl UsageRuntimeAccess for BlockingWriteQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn supports_first_byte_usage_fast_path(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }
}

#[async_trait]
impl UsageRecordWriter for BlockingPolicyQueueConfiguredUsageStore {
    async fn upsert_usage_record(
        &self,
        _record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageSettlementWriter for BlockingPolicyQueueConfiguredUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for BlockingPolicyQueueConfiguredUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for BlockingPolicyQueueConfiguredUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl UsageRuntimeAccess for BlockingPolicyQueueConfiguredUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        true
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        Some(Arc::clone(&self.queue))
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        self.policy_reads.fetch_add(1, Ordering::AcqRel);
        self.policy_started.notify_one();
        // Latch the gate: Notify is edge-triggered, and later policy reads
        // (or a waiter that subscribed after a single notify) must not hang.
        loop {
            if self.policy_released.load(Ordering::Acquire) {
                break;
            }
            let notified = self.release_policy.notified();
            if self.policy_released.load(Ordering::Acquire) {
                break;
            }
            notified.await;
        }
        Ok(UsageBodyCapturePolicy::default())
    }
}

#[async_trait]
impl UsageRecordWriter for FailingPolicyUsageStore {
    async fn upsert_usage_record(
        &self,
        record: UpsertUsageRecord,
    ) -> Result<Option<StoredRequestUsageAudit>, DataLayerError> {
        self.inner.upsert_usage_record(record).await
    }
}

#[async_trait]
impl UsageSettlementWriter for FailingPolicyUsageStore {
    fn has_usage_settlement_writer(&self) -> bool {
        false
    }

    async fn settle_usage(
        &self,
        _input: UsageSettlementInput,
    ) -> Result<Option<StoredUsageSettlement>, DataLayerError> {
        Ok(None)
    }
}

#[async_trait]
impl UsageBillingEventEnricher for FailingPolicyUsageStore {
    async fn enrich_usage_event(&self, _event: &mut UsageEvent) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl ManualProxyNodeCounter for FailingPolicyUsageStore {
    async fn increment_manual_proxy_node_requests(
        &self,
        _node_id: &str,
        _total_delta: i64,
        _failed_delta: i64,
        _latency_ms: Option<i64>,
    ) -> Result<(), DataLayerError> {
        Ok(())
    }
}

#[async_trait]
impl UsageRuntimeAccess for FailingPolicyUsageStore {
    fn has_usage_writer(&self) -> bool {
        true
    }

    fn has_usage_worker_queue(&self) -> bool {
        false
    }

    fn usage_worker_queue(&self) -> Option<Arc<dyn RuntimeQueueStore>> {
        None
    }

    async fn body_capture_policy(&self) -> Result<UsageBodyCapturePolicy, DataLayerError> {
        self.policy_reads.fetch_add(1, Ordering::AcqRel);
        Err(DataLayerError::Postgres(
            "forced policy read failure".to_string(),
        ))
    }
}

#[async_trait]
impl RuntimeQueueStore for FlakyAppendQueueStore {
    async fn ensure_consumer_group(
        &self,
        stream: &str,
        group: &str,
        start_id: &str,
    ) -> Result<(), DataLayerError> {
        self.inner
            .ensure_consumer_group(stream, group, start_id)
            .await
    }

    async fn append_fields_with_maxlen(
        &self,
        stream: &str,
        fields: &BTreeMap<String, String>,
        maxlen: Option<usize>,
    ) -> Result<String, DataLayerError> {
        self.append_attempts.fetch_add(1, Ordering::AcqRel);
        let active = self.active_appends.fetch_add(1, Ordering::AcqRel) + 1;
        self.max_active_appends.fetch_max(active, Ordering::AcqRel);
        if self.append_delay_ms > 0 {
            sleep(Duration::from_millis(self.append_delay_ms)).await;
        }
        let failed = self
            .remaining_failures
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current > 0).then(|| current - 1)
            })
            .is_ok();
        let result = if failed {
            Err(DataLayerError::Redis("forced append failure".to_string()))
        } else {
            self.inner
                .append_fields_with_maxlen(stream, fields, maxlen)
                .await
        };
        if result.is_ok() {
            self.successful_appends.fetch_add(1, Ordering::AcqRel);
        }
        self.active_appends.fetch_sub(1, Ordering::AcqRel);
        result
    }

    async fn read_group(
        &self,
        stream: &str,
        group: &str,
        consumer: &str,
        count: usize,
        block_ms: Option<u64>,
    ) -> Result<Vec<aether_runtime_state::RuntimeQueueEntry>, DataLayerError> {
        self.inner
            .read_group(stream, group, consumer, count, block_ms)
            .await
    }

    async fn claim_stale(
        &self,
        stream: &str,
        group: &str,
        consumer: &str,
        start_id: &str,
        config: aether_runtime_state::RuntimeQueueReclaimConfig,
    ) -> Result<Vec<aether_runtime_state::RuntimeQueueEntry>, DataLayerError> {
        self.inner
            .claim_stale(stream, group, consumer, start_id, config)
            .await
    }

    async fn ack(
        &self,
        stream: &str,
        group: &str,
        ids: &[String],
    ) -> Result<usize, DataLayerError> {
        self.inner.ack(stream, group, ids).await
    }

    async fn delete(&self, stream: &str, ids: &[String]) -> Result<usize, DataLayerError> {
        self.inner.delete(stream, ids).await
    }

    async fn stats(
        &self,
        stream: &str,
        group: Option<&str>,
    ) -> Result<aether_runtime_state::RuntimeQueueStats, DataLayerError> {
        self.inner.stats(stream, group).await
    }
}
