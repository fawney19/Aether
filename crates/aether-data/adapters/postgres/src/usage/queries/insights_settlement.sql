-- These fields require an explicit settlement. Other overview figures can
-- include pending amounts, so they cannot be used to compute spend.
count(*) FILTER (WHERE settlement_status='void') AS voided,
count(*) FILTER (WHERE settlement_status='settled' AND billable_amount IS NOT NULL) AS priced,
count(*) FILTER (WHERE settlement_status='settled' AND allocation_status='complete') AS allocated,
(sum(rated_amount) FILTER (WHERE settlement_status='settled'))::text AS rated,
(sum(billable_amount) FILTER (WHERE settlement_status='settled'))::text AS billable,
(sum(quota_covered_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS quota,
(sum(wallet_gift_debit_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS gift,
(sum(wallet_recharge_debit_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS recharge,
(sum(wallet_overdraft_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS overdraft,
(sum(wallet_consumed_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS wallet_consumed,
(sum(wallet_debit_amount) FILTER (WHERE settlement_status='settled' AND allocation_status='complete'))::text AS wallet_debit
