# Task for pi-pair.decision-auditor

审计 D:/goose/docs/decisions/chain.md 中 D-001 到 D-008 的历史决策补录。重点：用只读工具（ctx_read/read/ctx_grep/ctx_find；ctx_shell 仅只读命令如 ls/git log）核实每条 Decision 的 Context 中的可验证事实是否与 D:/goose 目录下的真实代码一致。必须专项核验：D-004 Handle 弱引用（不保活底层资源）、D-006 header_off 取 max(16, t_align)、D-003 alloc 挂 scope guard（排他借用）、D-005 C 侧补 gn_import 符号、D-008 Miri 用 Tree Borrows、D-007 字节级初始化不依赖 niche、D-001 保守扫描不写屏障边表、D-002 Island→Nest 命名。对每条输出判定（一致 ✓ / 偏离 ✗ / 需裁决 ⚠）+ 证据（文件路径、行号、代码片段与 context 对照）。要求输出审计报告全文（不要只给摘要），含每条决策的推理有效性/链一致性/校准检查。禁止修改任何文件。

## Acceptance Contract
Acceptance level: checked
Completion is not accepted from prose alone. End with a structured acceptance report.

Criteria:
- criterion-1: Implement the requested change without widening scope

Required evidence: changed-files, tests-added, commands-run, residual-risks, no-staged-files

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