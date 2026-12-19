-- no-transaction
-- Personal task lists read one owner in a stable order, one page plus one
-- row at a time. Keep status out of the prefix so unfiltered pages can stop
-- at the limit without sorting every task owned by the user.
CREATE INDEX CONCURRENTLY IF NOT EXISTS ix_video_tasks_user_page
    ON public.video_tasks (user_id, created_at DESC, updated_at DESC, id DESC);
