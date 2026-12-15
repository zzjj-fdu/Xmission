use chrono::{Datelike, NaiveDate};
use sqlx::SqlitePool;
use tauri::State;

use crate::course;
use crate::models::{CalendarCourseItem, CalendarTaskItem, DayCell};

/// 周一至周日 → 1~7。
fn weekday_of(date: NaiveDate) -> i64 {
    date.weekday().number_from_monday() as i64
}

async fn holiday_of(pool: &SqlitePool, date: NaiveDate) -> Result<(Option<String>, Option<bool>), String> {
    let row: Option<(String, bool)> =
        sqlx::query_as("SELECT name, is_off FROM holidays WHERE date = ?")
            .bind(date.format("%Y-%m-%d").to_string())
            .fetch_optional(pool)
            .await
            .map_err(|e| e.to_string())?;
    Ok(match row {
        Some((name, is_off)) => (Some(name), Some(is_off)),
        None => (None, None),
    })
}

/// 截止日落在当天的任务（含已完成）。deadline 可能是 RFC3339，按 YYYY-MM-DD 前缀匹配。
async fn tasks_due_on(pool: &SqlitePool, date: NaiveDate) -> Result<Vec<CalendarTaskItem>, String> {
    sqlx::query_as::<_, CalendarTaskItem>(
        "SELECT id, title, form, status FROM tasks
         WHERE deadline IS NOT NULL AND substr(deadline, 1, 10) = ?
         ORDER BY rowid",
    )
    .bind(date.format("%Y-%m-%d").to_string())
    .fetch_all(pool)
    .await
    .map_err(|e| e.to_string())
}

/// 单日聚合（供 get_month_view / get_day_detail 复用）。
async fn day_cell(pool: &SqlitePool, date: NaiveDate) -> Result<DayCell, String> {
    let (holiday_name, is_off) = holiday_of(pool, date).await?;
    let tasks_due = tasks_due_on(pool, date).await?;
    // 课程：周过滤（含 mask/parity/override 语义）后取当天 weekday 的槽
    let weekday = weekday_of(date);
    let filtered = course::weekly_courses_on_date(pool, date).await?;
    let mut courses: Vec<CalendarCourseItem> = Vec::new();
    for c in filtered {
        for s in &c.slots {
            if s.weekday == weekday {
                courses.push(CalendarCourseItem {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    color: c.color.clone(),
                    start_time: s.start_time.clone(),
                    end_time: s.end_time.clone(),
                    location: c.location.clone(),
                    all_day: false,source:None,context_code:None,
                });
            }
        }
    }
    #[cfg(not(feature="office"))]
    courses.extend(crate::canvas_sync::calendar_items(pool,date).await?);
    courses.sort_by(|a, b| a.start_time.cmp(&b.start_time));
    Ok(DayCell {
        date: date.format("%Y-%m-%d").to_string(),
        weekday,
        holiday_name,
        is_off,
        tasks_due,
        courses,
    })
}

/// 月视图：返回当月每一天的聚合（month 1~12）。
#[tauri::command]
pub async fn get_month_view(
    state: State<'_, SqlitePool>,
    year: i64,
    month: i64,
) -> Result<Vec<DayCell>, String> {
    month_cells(state.inner(),year,month).await
}

async fn month_cells(pool:&SqlitePool,year:i64,month:i64)->Result<Vec<DayCell>,String>{
    if !(1..=12).contains(&month) {
        return Err(format!("月份必须为 1~12：{month}"));
    }
    let year=i32::try_from(year).map_err(|_|"年份无效")?;
    let first = NaiveDate::from_ymd_opt(year, month as u32, 1)
        .ok_or_else(|| format!("日期无效：{year}-{month}"))?;
    let days = first.num_days_in_month() as u32;
    let end=first.checked_add_months(chrono::Months::new(1)).ok_or("月份超出范围")?;
    let start_key=first.format("%Y-%m-%d").to_string();let end_key=end.format("%Y-%m-%d").to_string();
    // Five reads per month: holiday range, task range, courses, slots, semester.
    let holidays=sqlx::query_as::<_,(String,String,bool)>("SELECT date,name,is_off FROM holidays WHERE date>=? AND date<?")
        .bind(&start_key).bind(&end_key).fetch_all(pool).await.map_err(|e|e.to_string())?
        .into_iter().map(|(date,name,off)|(date,(name,off))).collect::<std::collections::HashMap<_,_>>();
    let due=sqlx::query_as::<_,(String,String,String,String,String)>("SELECT substr(deadline,1,10),id,title,form,status FROM tasks WHERE deadline>=? AND deadline<? ORDER BY rowid")
        .bind(&start_key).bind(&end_key).fetch_all(pool).await.map_err(|e|e.to_string())?;
    let mut tasks=std::collections::HashMap::<String,Vec<CalendarTaskItem>>::new();
    for (date,id,title,form,status) in due{tasks.entry(date).or_default().push(CalendarTaskItem{id,title,form,status});}
    let all=course::fetch_all_courses(pool).await?;
    let semester=course::semester_start(pool).await?;
    #[cfg(not(feature="office"))]
    let mut dated=crate::canvas_sync::calendar_range(pool,first,end.pred_opt().ok_or("日期无效")?).await?;
    let mut cells = Vec::with_capacity(days as usize);
    for d in 1..=days {
        let date = first.with_day(d).unwrap();
        let key=date.format("%Y-%m-%d").to_string();let weekday=weekday_of(date);
        let week=semester.map(|start|course::teaching_week(date,start)).unwrap_or(0);
        let mut courses=Vec::new();
        for c in course::apply_week_filter(all.clone(),week,semester.is_some()){
            for s in &c.slots{if s.weekday==weekday{courses.push(CalendarCourseItem{id:c.id.clone(),name:c.name.clone(),color:c.color.clone(),start_time:s.start_time.clone(),end_time:s.end_time.clone(),location:c.location.clone(),all_day:false,source:None,context_code:None});}}
        }
        #[cfg(not(feature="office"))]
        courses.extend(dated.remove(&key).unwrap_or_default());
        courses.sort_by(|a,b|a.start_time.cmp(&b.start_time));
        let holiday=holidays.get(&key);
        cells.push(DayCell{date:key.clone(),weekday,holiday_name:holiday.map(|(name,_)|name.clone()),is_off:holiday.map(|(_,off)|*off),tasks_due:tasks.remove(&key).unwrap_or_default(),courses});
    }
    Ok(cells)
}

/// 单日详情。
#[tauri::command]
pub async fn get_day_detail(
    state: State<'_, SqlitePool>,
    date: String,
) -> Result<DayCell, String> {
    let date = NaiveDate::parse_from_str(date.trim(), "%Y-%m-%d")
        .map_err(|_| format!("日期格式不正确：「{date}」（应为 YYYY-MM-DD）"))?;
    day_cell(state.inner(), date).await
}

// ---------- 单元测试 ----------

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn calendar_keeps_manual_dates_without_generating_automatic_slots(){
        let root=std::env::temp_dir().join(format!("xmission-calendar-auto-{}",uuid::Uuid::new_v4()));let pool=crate::db::init_pool(&root).await.unwrap();
        let mut tx=pool.begin().await.unwrap();let task=crate::task_engine::create_task_tx(&mut tx,serde_json::from_value(serde_json::json!({"title":"synthetic calendar","form":"encounter","importance":5,"estimatedMin":25})).unwrap()).await.unwrap();tx.commit().await.unwrap();
        let date=chrono::Local::now().date_naive();
        sqlx::query("UPDATE tasks SET deadline=?,planned_date=? WHERE id=?").bind(date.to_string()).bind(date.to_string()).bind(&task.id).execute(&pool).await.unwrap();
        let day=day_cell(&pool,date).await.unwrap();assert_eq!(day.tasks_due[0].id,task.id);
        let month=month_cells(&pool,date.year() as i64,date.month() as i64).await.unwrap();assert_eq!(month.iter().find(|d|d.date==date.to_string()).unwrap().tasks_due[0].id,task.id);
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM planning_schedule").fetch_one(&pool).await.unwrap();assert_eq!(count,0);
        assert!(serde_json::to_value(day).unwrap().get("autoSchedule").is_none());
        pool.close().await;let _=std::fs::remove_dir_all(root);
    }
    #[tokio::test]
    async fn batched_month_matches_day_queries_with_overrides_and_leap_days(){
        let pool=sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::raw_sql("CREATE TABLE tasks(id TEXT,title TEXT,form TEXT,status TEXT,deadline TEXT);CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);CREATE TABLE holidays(date TEXT PRIMARY KEY,name TEXT,is_off INTEGER);CREATE TABLE courses(id TEXT,name TEXT,teacher TEXT,location TEXT,color TEXT,weeks_mask TEXT,week_parity TEXT);CREATE TABLE course_slots(id TEXT,course_id TEXT,weekday INTEGER,start_time TEXT,end_time TEXT,override_week INTEGER);
        INSERT INTO courses VALUES('c','课程',NULL,'教室','#abc','1-20','odd');
        INSERT INTO course_slots VALUES('s','c',1,'08:00','08:45',NULL),('o','c',1,'10:00','11:00',2);
        INSERT INTO holidays VALUES('2026-09-07','节日',1);
        INSERT INTO tasks VALUES('a','全天','encounter','open','2026-09-07'),('b','活动','encounter','done','2026-09-07T15:30:00+08:00'),('c','其他月份','encounter','open','2026-10-01'),('d','无时间','encounter','open',NULL);")
            .execute(&pool).await.unwrap();
        for semester in [None,Some("2026-08-31")]{
            if let Some(start)=semester{sqlx::query("INSERT INTO settings VALUES('semester_start',?)").bind(start).execute(&pool).await.unwrap();}
            for (year,month) in [(2026,9),(2026,10),(2024,2),(2026,12)]{
                let batch=month_cells(&pool,year,month).await.unwrap();
                for actual in batch{let expected=day_cell(&pool,NaiveDate::parse_from_str(&actual.date,"%Y-%m-%d").unwrap()).await.unwrap();assert_eq!(serde_json::to_value(actual).unwrap(),serde_json::to_value(expected).unwrap());}
            }
        }
        assert!(month_cells(&pool,i64::MAX,1).await.is_err());
        assert!(month_cells(&pool,2026,13).await.is_err());
        pool.close().await;
    }

    #[test]
    fn weekday_monday_based() {
        // 2026-08-31 是周一
        let d = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap();
        assert_eq!(weekday_of(d), 1);
        // 2026-09-06 是周日
        let d = NaiveDate::from_ymd_opt(2026, 9, 6).unwrap();
        assert_eq!(weekday_of(d), 7);
    }

    #[test]
    fn teaching_week_math() {
        let start = NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(); // 第 1 周周一
        assert_eq!(course::teaching_week(start, start), 1);
        assert_eq!(
            course::teaching_week(NaiveDate::from_ymd_opt(2026, 9, 6).unwrap(), start),
            1
        );
        assert_eq!(
            course::teaching_week(NaiveDate::from_ymd_opt(2026, 9, 7).unwrap(), start),
            2
        );
        // 开学前 → 周数 <= 0
        assert!(
            course::teaching_week(NaiveDate::from_ymd_opt(2026, 8, 30).unwrap(), start) <= 0
        );
    }
}
