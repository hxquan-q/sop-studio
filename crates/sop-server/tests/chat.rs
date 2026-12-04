//! 对话运行时：用假 Rebon 走一轮的推进、插话、立即插话、停止、出错、防空转、
//! 派子 Agent、主 Agent 进程的复用、换模型重启和空闲回收，以及重启应用时收尾未结束的轮次。
//!
//! 运行：`cargo test -p sop-server --test chat`

#[path = "../../sop-writer/tests/support/mod.rs"]
#[allow(dead_code, reason = "共用辅助里只用到版式和页面")]
mod support;

use std::error::Error;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::json;
use sop_agent::fake::FakeLauncher;
use sop_model::{
    Actor, ChatEvent, ChatMode, CompanyLibrary, EventBody, FlowStep, ModelRef, Page, Project,
    SubAgentState, Turn, TurnOutcome, UserMessage,
};
use sop_server::{ApiError, AppState, ChatConfig};
use sop_store::{NewTask, Store};
use support::{layout, page, tools};
use tempfile::TempDir;
use tokio::time::Instant;

type TestResult = Result<(), Box<dyn Error>>;

const ID: &str = "demo";
/// 测试用的模型服务密钥，不能出现在对话记录里。
const KEY: &str = "sk-test-secret";
/// 不希望触发空闲回收或空转判定的测试用的时限。
const LONG: Duration = Duration::from_secs(60);

fn library() -> Result<CompanyLibrary, Box<dyn Error>> {
    let mut lib: CompanyLibrary = serde_json::from_value(json!({
        "layouts": [], "standards": [], "tools": [], "stepPhrases": [],
        "standardParts": [], "consumables": []
    }))?;
    lib.layouts.push(layout()?);
    Ok(lib)
}

fn project() -> Result<Project, Box<dyn Error>> {
    Ok(serde_json::from_value(json!({
        "id": ID, "name": "示例产品", "model": "M-1", "revision": "V1.00",
        "route": [{"id": "OP2", "code": "OP2", "name": "装配支架", "kind": "assembly",
                   "keyStation": false, "noNewMaterial": false, "state": {"kind": "draft"}}],
        "book": [{"sheetName": "工序二", "kind": "operation", "operationId": "OP2", "hidden": false}],
        "views": [], "datums": [], "substitutions": []
    }))?)
}

fn recipe() -> Result<Page, Box<dyn Error>> {
    page("OP2", "工序二", 1, tools())
}

fn api<T>(result: Result<T, ApiError>) -> Result<T, Box<dyn Error>> {
    result.map_err(|e| format!("{} {}", e.status, e.message).into())
}

fn model(id: &str) -> ModelRef {
    ModelRef {
        provider_id: "local".into(),
        model: id.into(),
    }
}

fn message(text: &str) -> UserMessage {
    UserMessage {
        text: text.into(),
        mentions: Vec::new(),
        focus: None,
        attachments: Vec::new(),
    }
}

struct Harness {
    _dir: TempDir,
    side: Store,
    state: AppState,
    fake: FakeLauncher,
    cid: String,
}

/// 带项目 demo 的存储、两种模型的设置、在本机端口上服务的应用，以及一个归到 demo 的新对话。
async fn harness(idle: Duration, stall: Duration) -> Result<Harness, Box<dyn Error>> {
    let dir = TempDir::new()?;
    let mut store = Store::open(dir.path().join("data"))?;
    store.put_library(&library()?)?;
    store.put_project(&project()?, &[recipe()?])?;

    let root = dir.path().join("chat");
    fs::create_dir_all(&root)?;
    fs::write(
        root.join("chat-settings.json"),
        serde_json::to_vec(&json!({
            "providers": [{"id": "local", "name": "本机", "baseUrl": "http://127.0.0.1:1",
                           "apiKey": KEY, "models": [
                {"id": "m", "contextWindow": 128000, "maxOutputTokens": 8192, "vision": false},
                {"id": "m2", "contextWindow": 64000, "maxOutputTokens": 4096, "vision": false}]}],
            "subAgents": 3
        }))?,
    )?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base_url = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let fake = FakeLauncher::default();
    let mut config = ChatConfig::new(Arc::new(fake.clone()), root, base_url);
    config.idle = idle;
    config.stall = stall;
    let state = AppState::new(store, None, None, None)?.with_chat(config)?;
    tokio::spawn(sop_server::serve(listener, state.router()));

    let side = Store::open(dir.path().join("data"))?;
    let cid = side
        .create_conversation("新对话", Some(ID), ChatMode::Dispatch, model("m"))?
        .id;
    Ok(Harness {
        _dir: dir,
        side,
        state,
        fake,
        cid,
    })
}

impl Harness {
    async fn send(&self, text: &str) -> Result<Turn, Box<dyn Error>> {
        self.send_with(text, "m", false).await
    }

    async fn send_with(
        &self,
        text: &str,
        model_id: &str,
        interrupt: bool,
    ) -> Result<Turn, Box<dyn Error>> {
        api(self
            .state
            .send_message(
                &self.cid,
                message(text),
                ChatMode::Dispatch,
                model(model_id),
                interrupt,
            )
            .await)
    }

    /// 等这一轮结束，最多 10 秒。
    async fn outcome(&self, turn: &Turn) -> Result<TurnOutcome, Box<dyn Error>> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(outcome) = self.side.turn(&turn.id)?.outcome {
                return Ok(outcome);
            }
            if Instant::now() > deadline {
                return Err(format!("第 {} 轮 10 秒内没有结束", turn.seq).into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// 等事件里出现 `what`，最多 10 秒。
    async fn until(
        &self,
        what: &str,
        found: impl Fn(&[ChatEvent]) -> bool,
    ) -> Result<Vec<ChatEvent>, Box<dyn Error>> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let events = self.side.events(&self.cid, 0)?;
            if found(&events) {
                return Ok(events);
            }
            if Instant::now() > deadline {
                return Err(format!("10 秒内没有等到{what}").into());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn events(&self) -> Result<Vec<ChatEvent>, Box<dyn Error>> {
        Ok(self.side.events(&self.cid, 0)?)
    }
}

/// 某类发出者的回复正文，按顺序拼起来。
fn replies(events: &[ChatEvent], by: impl Fn(&Actor) -> bool) -> String {
    events
        .iter()
        .filter(|e| by(&e.actor))
        .filter_map(|e| match &e.body {
            EventBody::Reply { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn agent(actor: &Actor) -> bool {
    matches!(actor, Actor::Agent { .. })
}

fn said(text: &'static str) -> impl Fn(&[ChatEvent]) -> bool {
    move |events| replies(events, agent).contains(text)
}

#[tokio::test]
async fn turn_completes_and_the_process_stays_for_the_next() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h
        .send("!think 先看看\n!title 补齐用量\n!say 看完了")
        .await?;
    assert_eq!(turn.seq, 1);
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body, EventBody::Thought { text } if text.contains("先看看")
    )));
    assert_eq!(replies(&events, agent), "看完了");
    // Rebon 起的标题换掉默认标题。
    assert_eq!(h.side.conversation(&h.cid)?.title, "补齐用量");

    let next = h.send("再看一遍").await?;
    assert_eq!(next.seq, 2);
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    assert_eq!(replies(&h.events()?, agent), "看完了好的。");
    assert_eq!(h.fake.launches(), 1, "下一轮沿用同一个进程");

    let err = h
        .state
        .stop_turn(&h.cid)
        .await
        .err()
        .ok_or("没有进行中的一轮也能停止")?;
    assert_eq!(err.status, StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
async fn message_during_a_turn_is_steered_in() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!wait").await?;
    h.until("开始", said("开始")).await?;
    let same = h.send("顺便核对用量").await?;
    assert_eq!(same.id, turn.id, "运行中的消息并入同一轮");
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body, EventBody::Steer { message } if message.text == "顺便核对用量"
    )));
    assert!(replies(&events, agent).contains("收到：顺便核对用量"));
    Ok(())
}

#[tokio::test]
async fn interrupt_cancels_and_hands_over_the_message() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    h.send_with("改做工序二", "m", true).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    // 被打断的一段停下后，主 Agent 以插话接着答。
    assert_eq!(replies(&h.events()?, agent), "开始好的。");
    Ok(())
}

#[tokio::test]
async fn back_to_back_interrupts_keep_their_order() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    // 前一条答得慢，后一条一定落在同一轮里。
    h.send_with("!sleep 300\n!say 甲", "m", true).await?;
    let same = h.send_with("!say 乙", "m", true).await?;
    assert_eq!(same.id, turn.id);
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let replies = replies(&h.events()?, agent);
    let second = replies
        .find('乙')
        .ok_or(format!("后一条插话没交出去：{replies}"))?;
    // 前一条可能被后一条打断，也可能和后一条一起交；都不能排到后一条之后。
    assert!(
        replies.find('甲').is_none_or(|first| first < second),
        "{replies}"
    );
    Ok(())
}

#[tokio::test]
async fn stop_ends_the_turn() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let turn = h.send("!say 开始\n!hang").await?;
    h.until("开始", said("开始")).await?;
    api(h.state.stop_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Stopped);
    // 停下后能接着开新的一轮。
    let next = h.send("继续").await?;
    assert_eq!(h.outcome(&next).await?, TurnOutcome::Completed);
    Ok(())
}

#[tokio::test]
async fn provider_error_fails_the_turn_with_its_message() -> TestResult {
    let h = harness(LONG, LONG).await?;
    // 有的网关会在报错里回显密钥。
    let turn = h.send(&format!("!fail 额度用完 key={KEY}")).await?;
    let TurnOutcome::Failed { message } = h.outcome(&turn).await? else {
        return Err("模型服务出错时这一轮应失败".into());
    };
    assert!(message.contains("额度用完 key=***"), "{message}");
    let events = h.events()?;
    assert!(events.iter().any(|e| matches!(
        &e.body,
        EventBody::Error { message, provider } if message.contains("额度用完")
            && provider.as_deref() == Some("本机")
    )));
    // 测试里密钥是工程师自己打进消息的，只查 Studio 和 Agent 记下的部分。
    let recorded: Vec<&ChatEvent> = events
        .iter()
        .filter(|e| !matches!(e.body, EventBody::TurnStarted { .. }))
        .collect();
    assert!(
        !serde_json::to_string(&recorded)?.contains(KEY),
        "密钥进了对话记录"
    );
    Ok(())
}

#[tokio::test]
async fn repeated_calls_pause_until_resumed() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let call = "!tool tasks {}";
    let turn = h.send(&[call; 4].join("\n")).await?;
    let events = h
        .until("空转暂停", |events| {
            events
                .iter()
                .any(|e| matches!(e.body, EventBody::Stalled { .. }))
        })
        .await?;
    let repeat = events.iter().find_map(|e| match &e.body {
        EventBody::Stalled { repeat, .. } => repeat.clone(),
        _ => None,
    });
    assert_eq!(repeat.map(|r| r.count), Some(4));
    assert!(h.side.turn(&turn.id)?.outcome.is_none(), "暂停不结束这一轮");

    api(h.state.resume_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);
    let events = h.events()?;
    assert!(events.iter().any(|e| e.body == EventBody::Resumed));
    assert!(replies(&events, agent).ends_with("好的。"));

    let err = h
        .state
        .resume_turn(&h.cid)
        .await
        .err()
        .ok_or("没有暂停也能继续")?;
    assert_eq!(err.status, StatusCode::CONFLICT);
    Ok(())
}

#[tokio::test]
async fn silence_pauses_and_stop_ends() -> TestResult {
    let h = harness(LONG, Duration::from_millis(300)).await?;
    let turn = h.send("!hang").await?;
    h.until("空转暂停", |events| {
        events
            .iter()
            .any(|e| matches!(e.body, EventBody::Stalled { repeat: None, .. }))
    })
    .await?;
    api(h.state.stop_turn(&h.cid).await)?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Stopped);
    Ok(())
}

#[tokio::test]
async fn dispatched_sub_agent_reports_back() -> TestResult {
    let mut h = harness(LONG, LONG).await?;
    let task = h.side.add_task(
        &h.cid,
        None,
        &Actor::Engineer { name: None },
        NewTask {
            title: "补齐用量".into(),
            done_when: "用量与 BOM 一致".into(),
            step: FlowStep::Draft,
            depends_on: Vec::new(),
            operation_ids: vec!["OP2".into()],
        },
    )?;
    let args = json!({"taskId": task.id, "scope": "draft", "operationIds": ["OP2"],
                      "brief": "!say 起草完了"});
    let turn = h.send(&format!("!tool dispatch {args}")).await?;
    assert_eq!(h.outcome(&turn).await?, TurnOutcome::Completed);

    let events = h.events()?;
    let states: Vec<&SubAgentState> = events
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::SubAgent { agent } if agent.id == "sa1" => Some(&agent.state),
            _ => None,
        })
        .collect();
    assert!(matches!(states.first(), Some(SubAgentState::Running)));
    let Some(SubAgentState::Completed { summary, .. }) = states.last() else {
        return Err(format!("子 Agent 没有交差：{states:?}").into());
    };
    assert_eq!(summary, "起草完了");
    let sub = |a: &Actor| matches!(a, Actor::SubAgent { agent_id } if agent_id == "sa1");
    assert_eq!(replies(&events, sub), "起草完了");
    // 主 Agent 收到交差通知后又答了一段。
    assert_eq!(replies(&events, agent), "好的。");

    let allow = h.fake.allow_lists();
    assert_eq!(allow.len(), 2);
    assert!(allow[0].contains("dispatch"));
    assert!(!allow[1].contains("dispatch"), "子 Agent 不能再派活");
    Ok(())
}

#[tokio::test]
async fn model_change_restarts_and_resumes_the_session() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let first = h.send("你好").await?;
    assert_eq!(h.outcome(&first).await?, TurnOutcome::Completed);
    let second = h.send_with("换个模型", "m2", false).await?;
    assert_eq!(h.outcome(&second).await?, TurnOutcome::Completed);
    assert_eq!((h.fake.launches(), h.fake.loads()), (2, 1));
    assert_eq!(h.side.conversation(&h.cid)?.model, model("m2"));
    Ok(())
}

#[tokio::test]
async fn idle_process_is_reclaimed_and_resumed() -> TestResult {
    let h = harness(Duration::from_millis(200), LONG).await?;
    let first = h.send("你好").await?;
    assert_eq!(h.outcome(&first).await?, TurnOutcome::Completed);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let second = h.send("还在吗").await?;
    assert_eq!(h.outcome(&second).await?, TurnOutcome::Completed);
    assert_eq!((h.fake.launches(), h.fake.loads()), (2, 1));
    Ok(())
}

#[tokio::test]
async fn unknown_model_is_refused_before_the_turn_starts() -> TestResult {
    let h = harness(LONG, LONG).await?;
    let err = h
        .send_with("你好", "missing", false)
        .await
        .err()
        .ok_or("不存在的模型也能开始")?;
    assert!(err.to_string().contains("missing"), "{err}");
    assert!(h.side.turns(&h.cid)?.is_empty());
    Ok(())
}

#[test]
fn restart_fails_unfinished_turns() -> TestResult {
    let dir = TempDir::new()?;
    let store = Store::open(dir.path().join("data"))?;
    let cid = store
        .create_conversation("新对话", None, ChatMode::Ask, model("m"))?
        .id;
    let mut side = Store::open(dir.path().join("data"))?;
    let turn = side.start_turn(&cid, message("你好"), ChatMode::Ask, model("m"))?;
    AppState::new(store, None, None, None)?;
    assert!(matches!(
        side.turn(&turn.id)?.outcome,
        Some(TurnOutcome::Failed { .. })
    ));
    Ok(())
}
