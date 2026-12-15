# 原版本地ICS导入 · 2026-12-01

有效源码根为项目根。独立入口 src/components/ics/IcsImport.tsx，导出 IcsImport({onImport})；回调调用 invoke('import_local_ics',{source,items})。Rust src-tauri/src/local_ics.rs 需主管在lib.rs声明模块并注册命令，本轮未写共享注册/连接页。校园负责人可在 OriginalFudanConnection 的课程日历tab挂载。未完成注册前不要称正常入口可用。

纯解析 parse.mjs；本地file.text，不请求URL、不上传文件或ICS正文。本人指定来源标记及学期范围、预览并排除记录、确认类型后才能写入。只将标题/日期/时长写成原版任务；独立local_ics_uid_map以来源与UID的SHA256映射，保留已删任务映射防止重复导入复活。重复UID只跳过，不更新已存在记录；改期/取消须人工核对。来源标签同学校账号需稳定；不要填订阅秘密URL。没有扩展订阅、登录或提交权限。

支持：VEVENT/VTODO，UTC带Z时间、VALUE=DATE全天/日期截止、折行和转义；UTC转换为本机时间存原任务。范围按原UTC日期/全天日期筛选，非本机时区日期。DTEND仅用于时长，不将全天结束日当截止。事件、截止、全天分别呈现；不生成课程。明确拒绝TZID、浮动时间、RRULE/RDATE/EXDATE/RECURRENCE-ID和取消条目，防止错课。缺UID或标题不导入。不是完整RFC5545实现。

合成测试：node --test src/components/ics/parse.test.mjs，3项通过。Rust命令待注册和集成编译/存储回归；UI正常入口截图待校园负责人挂载。不可声称已全链路验收或已发布。

## 官方来源（12/1核实）

- Instructure： https://community.instructure.com/en/en/kb/articles/662804-how-do-i-view-the-calendar-ical-feed-to-import-and-subscribe-to-an-external-calendar 。支持下载ICS；含日历事件和作业，不含To Do；最多1000项，过去30天/未来366天。学校未发布或导出范围外的数据不会凭空出现。
- 复旦校方： https://ecampus.fudan.edu.cn/_upload/article/files/de/9a/7d78b4664a278343343f5038296c/c975fb90-be88-4b5f-b34e-a9d5453d76a2.pdf ，eLearning基于Canvas；不证明本轮已授权登录或所有课程日历完整。
- 上海交大校方： https://v.sjtu.edu.cn/guide/file/canvas%40sjtu_quickstart.pdf ，教学日历包含学习活动与作业截止。
- 香港科技大学校方： https://cei.hkust.edu.hk/files/hkust_canvas_student_guide.pdf ，Canvas日历仅课程作业和事件，正式课表来自SIS，不应由ICS冒充正式课表。
- 其他学校例：康奈尔 https://learn.canvas.cornell.edu/getting-started-with-the-canvas-calendar/ ，官方说明日历事件/截止可导出。

这些来源只证明平台和导出方式，不证明任何具体学生账号或本机已登录授权。导入是单次快照，不能提交作业或更新校方。


## 12/1 增量与当前准确边界

当前已支持2000–2100现代学期的 TZID=Asia/Shanghai、Asia/Hong_Kong（UTC+8）和UTC；UTC与DATE仍支持。解析范围以原文件日期筛选，UTC跨日不会错误移出学校学期。存储保留RFC3339偏移时间，不转换为主机naive时间。未知TZID、浮动时间和RRULE/EXDATE仍明确跳过；检查package/Cargo未发现已用成熟ICS/RRULE库，本轮未引入新依赖。4项解析测试在TZ=America/Los_Angeles与Asia/Shanghai均通过。

修正form为side_quest；命令限定原版产品且window.label=main。lib.rs已由主管注册。来源/UID映射当前为本地原值（sha2仅office可选，原版不可用，未擅改依赖）；早期SHA256描述作废。源标记不得填私密URL。映射没有删除级联；重复UID（即使标题或时间变化）一律跳过，保留本人手改/删除。当前不提供UID修订合并或恢复删除UI，需用户人工核对，不能宣称自动同步。

真实SQLite回归已写在local_ics.rs tests，复用全部迁移与create_task_tx：确认导入、重复跳过、手改保留、删除不复活。命令 cargo test --manifest-path src-tauri/Cargo.toml --lib local_ics --offline --features chrono/serde；显式feature用于绕过现有diagnostics DateTime serde编译问题，不改共享配置。日志 artifacts/local-ics-rust-test.log，当前待构建锁/执行结果，尚不宣称通过。正常连接页挂载与截图仍待入口负责人接入。

## 最终验证回执

- 主管已注册命令；校园负责人已在 OriginalFudanConnection.tsx 增加未登录也可用的「导入校园日历文件」入口，本模块未重写其文件。
- node --test src/components/ics/parse.test.mjs：4/4通过，并在洛杉矶/上海主机TZ重跑通过。重复UID记录全部拒绝，多日全天不截断。每周重复/EXDATE未可靠实现，预览明确跳过。
- cargo test --manifest-path src-tauri/Cargo.toml --lib local_ics --offline --features chrono/serde：1/1真实SQLite测试通过，0失败；日志 artifacts/local-ics-rust-test.log。复用原库迁移和create_task_tx，验证side_quest实际写入、重复跳过、用户手改保护、删除后不复活。本次通过不表示全项目其他检查通过。
- tsc --noEmit退出0。
- node src/components/ics/qa-build.mjs 后 python src/components/ics/qa-browser.py：真实Edge隔离context渲染真实OriginalFudanConnection，从未连接学校入口打开ICS，上传合成文件、范围预览、确认前无写调用、本人改为截止类型、确认触发import_local_ics参数及UTC+8换算均通过。截图 synthetic-confirm.png。浏览器存储invoke是替身；Rust真实SQLite测试独立执行，未称原生窗口同链验收。
- UI复用原版JrpgButton/QuestPanel与现有主题，自有ics.css仅做表单布局；无新增依赖。qa-bundle.js/css为复验生成物，可用qa-build重新生成，交付时移除。
- 仅保留本地导入任务，不将普通作业/考试/全天事件当正式课程；没有学校授权、真实校园提交、真实私人文件、外部发送或发布。
