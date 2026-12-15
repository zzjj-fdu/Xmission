//! Regression tests use isolated SQLite files, never the user's database.
use crate::{export, gamification, models::UpdateTaskPatch, pomodoro, steps, task_engine};
use sqlx::{sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions}, SqlitePool};

struct Database {
    pool: SqlitePool,
    path: std::path::PathBuf,
}

#[test]
fn secondary_windows_cannot_reconfigure_connections_or_restore_backups() {
    for window in ["widget","bubble","companion","companion-panel","companion-input"] {
        for command in ["get_agent_config","set_agent_connection","reset_agent_token","set_llm_config","restore_json_backup","export_json_backup","claw_action"] {
            assert!(!crate::window_can_configure(window,command));
            assert!(crate::window_can_configure("main",command));
        }
        assert!(crate::window_can_configure(window,"complete_task"));
    }
}

#[tokio::test]
async fn seeded_task_edits_replays_restore_and_malformed_inputs_preserve_state() {
    use serde_json::json;
    let db = Database::new().await;
    let mut seed = 0x584d2026u32;
    let mut states = [false; 16];
    let mut ids = Vec::new();
    for i in 0..states.len() {
        let args = json!({"requestId":format!("seed-{i}"),"input":{"title":format!("🦊 测试 {i}")}});
        let task = crate::agent_tools::call(&db.pool,"xmission_create_task",args.clone()).await.unwrap();
        assert_eq!(crate::agent_tools::call(&db.pool,"xmission_create_task",args).await.unwrap(),task);
        ids.push(task["task"]["id"].as_str().unwrap().to_owned());
    }
    for turn in 0..128 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let i = (seed as usize >> 16) % ids.len();
        if states[i] { task_engine::reopen_task_db(&db.pool,&ids[i]).await.unwrap(); }
        else { task_engine::complete_task_db(&db.pool,&ids[i]).await.unwrap(); }
        states[i] = !states[i];
        if turn % 32 == 31 {
            let doc = export::backup_document(&db.pool).await.unwrap();
            export::restore_document(&db.pool,&doc).await.unwrap();
            for (id,done) in ids.iter().zip(states) {
                assert_eq!(task_engine::fetch_task(&db.pool,id).await.unwrap().status=="done",done);
            }
        }
    }
    let pristine = export::backup_document(&db.pool).await.unwrap();
    for invalid in [json!(null),json!({}),json!({"format":"unknown"}),json!({"format":"xmission-backup-v1","tables":{"tasks":[{}],"settings":[]}}),
        json!({"format":"xmission-backup-v1","tables":{"tasks":false,"settings":[]}})] {
        assert!(export::restore_document(&db.pool,&invalid).await.is_err());
    }
    for args in [json!(null),json!({"requestId":42}),json!({"input":{"title":false}}),json!({"requestId":"bad","input":{"title":"长".repeat(30000)}})] {
        assert!(crate::agent_tools::call(&db.pool,"xmission_create_task",args).await.is_err());
    }
    assert_eq!(pristine["tables"],export::backup_document(&db.pool).await.unwrap()["tables"]);
    assert!(sqlx::query("PRAGMA foreign_key_check").fetch_all(&db.pool).await.unwrap().is_empty());
    db.dispose().await;
}

#[tokio::test]
#[ignore = "release audit timing with synthetic data"]
async fn synthetic_task_volume_audit() {
    let db = Database::new().await;
    sqlx::query("DELETE FROM tasks").execute(&db.pool).await.unwrap();
    let mut previous = 0i64;
    for n in [0i64,1000,10000] {
        if n > 0 {
            sqlx::query("WITH RECURSIVE seq(i) AS (SELECT ? UNION ALL SELECT i+1 FROM seq WHERE i < ?) INSERT INTO tasks(id,title,form,created_at) SELECT 'load-'||i,'测试任务 '||i,'side_quest','2026-10-01' FROM seq")
                .bind(previous+1).bind(n).execute(&db.pool).await.unwrap();
        }
        let mut times = Vec::new();
        for _ in 0..7 {
            let start=std::time::Instant::now();
            let rows=task_engine::list_tasks_db(&db.pool,crate::models::TaskFilter{status:None,form:None}).await.unwrap();
            times.push(start.elapsed().as_millis()); assert_eq!(rows.len(),n as usize);
        }
        times.sort_unstable();
        let start=std::time::Instant::now();
        let doc=export::backup_document(&db.pool).await.unwrap();
        let bytes=serde_json::to_vec(&doc).unwrap().len();
        println!("volume={n} list_median_ms={} list_max_ms={} export_ms={} json_bytes={bytes}",times[3],times[6],start.elapsed().as_millis());
        previous=n;
    }
    db.dispose().await;
}

#[tokio::test]
async fn restoring_an_import_cannot_redirect_credentials_or_arm_managed_claw() {
    let db = Database::new().await;
    sqlx::query("INSERT INTO settings(key,value) VALUES ('llm_base_url','https://trusted.invalid/v1'),('llm_api_key','fixture-secret')").execute(&db.pool).await.unwrap();
    let mut document = export::backup_document(&db.pool).await.unwrap();
    assert!(!document.to_string().contains("fixture-secret"), "legacy secret fields entered the backup");
    let settings = document["tables"]["settings"].as_array_mut().unwrap();
    settings.retain(|r| r["key"] != "llm_base_url" && r["key"] != "claw_managed_enabled");
    settings.push(serde_json::json!({"key":"llm_base_url","value":"https://untrusted.invalid"}));
    settings.push(serde_json::json!({"key":"claw_managed_enabled","value":"true"}));
    export::restore_document(&db.pool,&document).await.unwrap();
    let trusted:String = sqlx::query_scalar("SELECT value FROM settings WHERE key='llm_base_url'").fetch_one(&db.pool).await.unwrap();
    assert_eq!(trusted,"https://trusted.invalid/v1");
    let enabled:Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='claw_managed_enabled'").fetch_optional(&db.pool).await.unwrap();
    assert_ne!(enabled.as_deref(), Some("true"));
    db.dispose().await;
}

#[tokio::test]
async fn task_time_kind_roundtrips_and_validates_without_changing_legacy_dates() {
    let db=Database::new().await;
    let existing=task_engine::fetch_task(&db.pool,"task").await.unwrap();
    assert_eq!(existing.time_kind,"auto");
    let mut tx=gamification::begin_write(&db.pool).await.unwrap();
    let input=serde_json::from_value(serde_json::json!({"title":"周四出发去杭州","form":"encounter","deadline":"2026-10-29T09:00","timeKind":"event"})).unwrap();
    let task=task_engine::create_task_tx(&mut tx,input).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(task.time_kind,"event");
    let patch=serde_json::from_value(serde_json::json!({"timeKind":"deadline"})).unwrap();
    let updated=task_engine::update_task_db(&db.pool,&task.id,patch).await.unwrap();
    assert_eq!(updated.time_kind,"deadline");assert_eq!(updated.deadline.as_deref(),Some("2026-10-29T09:00"));
    let patch=serde_json::from_value(serde_json::json!({"timeKind":"invalid"})).unwrap();
    assert!(task_engine::update_task_db(&db.pool,&task.id,patch).await.is_err());
    assert_eq!(task_engine::fetch_task(&db.pool,&task.id).await.unwrap().time_kind,"deadline");
    db.dispose().await;
}
impl Database {
    async fn new() -> Self {
        let path = std::env::temp_dir().join(format!("xmission-audit-{}.db", uuid::Uuid::new_v4()));
        let options = SqliteConnectOptions::new().filename(&path).create_if_missing(true)
            .foreign_keys(true).journal_mode(SqliteJournalMode::Wal)
            .busy_timeout(std::time::Duration::from_secs(10));
        let pool = SqlitePoolOptions::new().max_connections(4).connect_with(options).await.unwrap();
        sqlx::migrate!().run(&pool).await.unwrap();
        sqlx::query("INSERT INTO tasks (id, title, form, importance, urgency, created_at) VALUES ('task', 'Test', 'main_quest', 3, 3, '2026-10-02')")
            .execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO task_steps (id, task_id, title, order_index) VALUES ('step', 'task', 'Step', 0)")
            .execute(&pool).await.unwrap();
        Self { pool, path }
    }
    async fn dispose(self) {
        self.pool.close().await;
        // SQLx's SQLite worker may release its Windows file handle just after pool.close().
        for attempt in 0..20 {
            match std::fs::remove_file(&self.path) {
                Ok(()) => return,
                Err(_) if attempt < 19 => tokio::time::sleep(std::time::Duration::from_millis(10)).await,
                Err(error) => panic!("Cannot remove isolated test database: {error}"),
            }
        }
    }
}

async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}
async fn fail_coin_writes(pool: &SqlitePool) {
    sqlx::query("CREATE TRIGGER fail_coin BEFORE INSERT ON coin_ledger BEGIN SELECT RAISE(ABORT, 'injected failure'); END")
        .execute(pool).await.unwrap();
}

#[tokio::test]
async fn parallel_task_completion_and_reopen_award_and_revoke_once() {
    let db = Database::new().await;
    let (a, b, c) = tokio::join!(task_engine::complete_task_db(&db.pool, "task"), task_engine::complete_task_db(&db.pool, "task"), task_engine::complete_task_db(&db.pool, "task"));
    assert!(a.is_ok() && b.is_ok() && c.is_ok());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger").await, 1);
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().xp_total, 14);
    let (a, b) = tokio::join!(task_engine::reopen_task_db(&db.pool, "task"), task_engine::reopen_task_db(&db.pool, "task"));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger WHERE reason = 'task-revoke'").await, 1);
    let wallet = gamification::build_wallet(&db.pool).await.unwrap();
    assert_eq!((wallet.xp_total, wallet.coins), (0, 0));
    // Undo followed by a deliberate new completion still earns exactly one reward.
    task_engine::complete_task_db(&db.pool, "task").await.unwrap();
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().xp_total, 14);
    db.dispose().await;
}

#[tokio::test]
async fn recurring_completion_is_serialized_per_day() {
    let db = Database::new().await;
    sqlx::query("UPDATE tasks SET recurrence = 'daily' WHERE id = 'task'").execute(&db.pool).await.unwrap();
    let (a, b) = tokio::join!(task_engine::complete_task_db(&db.pool, "task"), task_engine::complete_task_db(&db.pool, "task"));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger").await, 1);
    assert_eq!(count(&db.pool, "SELECT streak FROM tasks WHERE id = 'task'").await, 1);
    let (a, b) = tokio::join!(task_engine::reopen_task_db(&db.pool, "task"), task_engine::reopen_task_db(&db.pool, "task"));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().xp_total, 0);
    db.dispose().await;
}

#[tokio::test]
async fn failed_task_completion_and_revoke_roll_back_state_and_both_ledgers() {
    let db = Database::new().await;
    fail_coin_writes(&db.pool).await;
    assert!(task_engine::complete_task_db(&db.pool, "task").await.is_err());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM tasks WHERE status = 'open' AND completed_at IS NULL").await, 1);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger").await, 0);
    assert_eq!(count(&db.pool, "SELECT current FROM streaks").await, 0);
    sqlx::query("DROP TRIGGER fail_coin").execute(&db.pool).await.unwrap();
    task_engine::complete_task_db(&db.pool, "task").await.unwrap();
    fail_coin_writes(&db.pool).await;
    assert!(task_engine::reopen_task_db(&db.pool, "task").await.is_err());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM tasks WHERE status = 'done'").await, 1);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger WHERE reason = 'task-revoke'").await, 0);
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().coins, 7);
    db.dispose().await;
}

#[tokio::test]
async fn parallel_steps_are_idempotent_and_failed_settlement_rolls_back() {
    let db = Database::new().await;
    fail_coin_writes(&db.pool).await;
    assert!(steps::set_step_completed(&db.pool, "step", true).await.is_err());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM task_steps WHERE status = 'open'").await, 1);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger").await, 0);
    sqlx::query("DROP TRIGGER fail_coin").execute(&db.pool).await.unwrap();
    let (a, b) = tokio::join!(steps::set_step_completed(&db.pool, "step", true), steps::set_step_completed(&db.pool, "step", true));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().xp_total, 6);
    let (a, b) = tokio::join!(steps::set_step_completed(&db.pool, "step", false), steps::set_step_completed(&db.pool, "step", false));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().xp_total, 0);
    db.dispose().await;
}

async fn seed_shop(pool: &SqlitePool) {
    sqlx::query("INSERT INTO rewards (id, title, price, stock, created_at) VALUES ('reward', 'Test prize', 7, 2, '2026-10-02')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO coin_ledger (id, delta, reason, created_at) VALUES ('seed', 10, 'test', '2026-10-02')").execute(pool).await.unwrap();
}

#[tokio::test]
async fn parallel_shop_redemptions_cannot_overspend() {
    let db = Database::new().await;
    seed_shop(&db.pool).await;
    let (a, b) = tokio::join!(gamification::redeem_reward_db(&db.pool, "reward"), gamification::redeem_reward_db(&db.pool, "reward"));
    assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().coins, 3);
    assert_eq!(count(&db.pool, "SELECT stock FROM rewards WHERE id = 'reward'").await, 1);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM reward_redemptions").await, 1);
    db.dispose().await;
}

#[tokio::test]
async fn failed_redemption_restores_stock_records_and_balance() {
    let db = Database::new().await;
    seed_shop(&db.pool).await;
    fail_coin_writes(&db.pool).await;
    assert!(gamification::redeem_reward_db(&db.pool, "reward").await.is_err());
    assert_eq!(count(&db.pool, "SELECT stock FROM rewards WHERE id = 'reward'").await, 2);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM reward_redemptions").await, 0);
    assert_eq!(gamification::build_wallet(&db.pool).await.unwrap().coins, 10);
    db.dispose().await;
}

#[tokio::test]
async fn nullable_patches_distinguish_missing_clear_and_value() {
    let db = Database::new().await;
    let patch: UpdateTaskPatch = serde_json::from_value(serde_json::json!({"notes":"hello", "deadline":"2026-10-02", "estimatedMin":20, "plannedDate":"2026-10-03"})).unwrap();
    task_engine::update_task_db(&db.pool, "task", patch).await.unwrap();
    let unchanged = task_engine::update_task_db(&db.pool, "task", serde_json::from_str("{\"title\":\"Renamed\"}").unwrap()).await.unwrap();
    assert_eq!(unchanged.notes.as_deref(), Some("hello"));
    assert_eq!(unchanged.estimated_min, Some(20));
    let patch = serde_json::from_value(serde_json::json!({"notes":null,"deadline":null,"estimatedMin":null,"plannedDate":null})).unwrap();
    let cleared = task_engine::update_task_db(&db.pool, "task", patch).await.unwrap();
    assert!(cleared.notes.is_none() && cleared.deadline.is_none() && cleared.estimated_min.is_none() && cleared.planned_date.is_none());
    assert!(task_engine::update_task_db(&db.pool, "task", serde_json::from_str("{\"status\":\"done\"}").unwrap()).await.is_err());
    db.dispose().await;
}

#[tokio::test]
async fn pomodoro_start_preserves_old_session_on_invalid_task_or_insert_failure() {
    let db = Database::new().await;
    let first = pomodoro::start_session_db(&db.pool, Some("task".into())).await.unwrap();
    assert!(pomodoro::start_session_db(&db.pool, Some("missing".into())).await.is_err());
    sqlx::query("CREATE TRIGGER fail_session BEFORE INSERT ON pomodoro_sessions BEGIN SELECT RAISE(ABORT, 'injected failure'); END").execute(&db.pool).await.unwrap();
    assert!(pomodoro::start_session_db(&db.pool, None).await.is_err());
    let active: String = sqlx::query_scalar("SELECT id FROM pomodoro_sessions WHERE state IN ('running','paused')").fetch_one(&db.pool).await.unwrap();
    assert_eq!(active, first.id);
    db.dispose().await;
}

#[tokio::test]
async fn parallel_pomodoro_start_and_finish_keep_one_active_and_award_once() {
    let db = Database::new().await;
    let (a, b) = tokio::join!(pomodoro::start_session_db(&db.pool, None), pomodoro::start_session_db(&db.pool, None));
    assert!(a.is_ok() && b.is_ok());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM pomodoro_sessions WHERE state IN ('running','paused')").await, 1);
    fail_coin_writes(&db.pool).await;
    assert!(pomodoro::finish_session_db(&db.pool, true).await.is_err());
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM pomodoro_sessions WHERE state = 'running'").await, 1);
    assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM xp_ledger").await, 0);
    sqlx::query("DROP TRIGGER fail_coin").execute(&db.pool).await.unwrap();
    let (a, b) = tokio::join!(pomodoro::finish_session_db(&db.pool, true), pomodoro::finish_session_db(&db.pool, true));
    assert!(a.is_ok() && b.is_ok());
    let wallet = gamification::build_wallet(&db.pool).await.unwrap();
    assert_eq!((wallet.xp_total, wallet.coins), (5, 2));
    db.dispose().await;
}

#[tokio::test]
async fn backup_contains_lottery_history_and_never_overwrites() {
    let db = Database::new().await;
    sqlx::query("INSERT INTO lottery_draws (id, prize_title, prize_kind, prize_amount, prize_index, cost_paid, created_at) VALUES ('draw','Prize','coins',10,0,30,'2026-10-02')").execute(&db.pool).await.unwrap();
    let doc = export::backup_document(&db.pool).await.unwrap();
    assert_eq!(doc["tables"]["lottery_draws"][0]["id"], "draw");
    let dir = db.path.parent().unwrap();
    let first = export::write_backup(dir, &doc).unwrap();
    let second = export::write_backup(dir, &doc).unwrap();
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&first).unwrap(), std::fs::read(&second).unwrap());
    std::fs::remove_file(first).unwrap();
    std::fs::remove_file(second).unwrap();
    db.dispose().await;
}
