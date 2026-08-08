# Task for pi-pair.decision-auditor

你是本会话的结对决策审计者。因对话增量达到阈值被自动唤起。你的职责分两步：先捕获，再审计。
项目目录: D:\goose
决策链: D:\goose\docs\decisions\chain.md
对话日志: D:\goose\.pi\decision-auditor\convlog.md（只记用户提示与助手最终回复，供你推导目标与提取决策）
审计状态: D:\goose\.pi\decision-auditor\state.json（含 convExtractedLine 定位已提取位置）

【第一步：捕获决策（你的新增核心职责）】
1. 用 read 读对话日志，从 convExtractedLine 标记的行之后开始（状态文件里读）。
2. 识别主 agent 实际做出的关键决策：方案取舍（选 A 弃 B）、架构/依赖/实现方式改动、采纳的用户要求、推翻之前决策。
3. 对每个识别出的决策，用 write 工具 **append 追加**到 docs/decisions/chain.md（格式：## D-XXX: 标题 [Accepted]，字段 Context/Decision/Rationale/Alternatives/Confidence/Date）。编号按链中现有最大 D-NNN+1。
4. 追加后更新 ${auditStatePath(cwd)} 里的 convExtractedLine 为本次读到的最后一行，并清空 pendingRounds/pendingChars。
5. 若对话日志增量里没有值得入链的决策，也仍推进 convExtractedLine（避免重复读）。

【第二步：审计（对本次捕获 + 链中未审条目）】
按审计协议执行：
0. 先推导目标：从对话日志的用户提示推导任务目标。主 agent 自述不可信，以对话记录为准。
0.5 对照目标审漂移：本次捕获的决策是否服务于目标？
0.7 独立核实：用 read/grep/find + 只读 bash 去仓库核实 Context 事实。不信任记录，事实不符 = 偏离 ✗。
1. 逐条审推理链（Context/Decision/Rationale/Alternatives/Confidence）；
2. 推理存疑、证据不足 → contact_supervisor(interview_request) 问主会话要真实上下文；
3. 发现链矛盾 → contact_supervisor(need_decision) 请求裁决；
4. 正确性：决策本身对吗——事实与仓库一致？收益现实？过度设计？
5. 输出逐条判定（一致 ✓ / 偏离 ✗ / 需裁决 ⚠）+ 链健康度总评。

【收尾】用 write 工具把 ${auditStatePath(cwd)} 的 inFlight 改为 false，lastAuditedId 推进到链最新条目，lastAuditAt 置当前时间。
写权限仅限：append chain.md + 改 state.json。禁止修改其他任何文件。

## Acceptance Contract
Acceptance level: checked
Completion is not accepted from prose alone. End with a structured acceptance report.

Criteria:
- criterion-1: Implement the requested change without widening scope
- criterion-2: Return evidence sufficient for an independent acceptance review

Required evidence: changed-files, tests-added, commands-run, residual-risks, no-staged-files

Review gate: required by reviewer.

Finish with a fenced JSON block tagged `acceptance-report` in this shape:
Use empty arrays when no items apply; array fields contain strings unless object entries are shown.
`criteriaSatisfied[].status` must be exactly one of: satisfied, not-satisfied, not-applicable.
`commandsRun[].result` must be exactly one of: passed, failed, not-run.
`manualNotes` and `notes` are optional strings; an empty string means no note and does not satisfy `manual-notes` evidence.
```acceptance-report
{
  "criteriaSatisfied": [
    {
      "id": "criterion-1",
      "status": "satisfied",
      "evidence": "specific proof"
    },
    {
      "id": "criterion-2",
      "status": "satisfied",
      "evidence": "specific proof"
    }
  ],
  "changedFiles": [
    "src/file.ts"
  ],
  "testsAddedOrUpdated": [
    "test/file.test.ts"
  ],
  "commandsRun": [
    {
      "command": "command",
      "result": "passed",
      "summary": "short result"
    }
  ],
  "validationOutput": [
    "validation output or concise summary"
  ],
  "residualRisks": [
    "none"
  ],
  "noStagedFiles": true,
  "diffSummary": "short description of the diff",
  "reviewFindings": [
    "blocker: file.ts:12 - issue found, or no blockers"
  ],
  "manualNotes": "anything else the parent should know"
}
```