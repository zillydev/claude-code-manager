import { describe, it, expect } from "vitest";
import {
  manageTaskBody,
  parseTaskOutput,
  scheduleBody,
  skillLine,
  taskOutputBody,
  taskOutputLine,
  taskRow,
  taskStopLine,
  taskUpdateBody,
  updateStepsBody,
} from "./taskCalls";
import { toolInputText, toolResultText } from "./findMatches";

describe("taskCalls", () => {
  it("a skill's launch notice reads as one line; its args as markdown", () => {
    expect(skillLine("Launching skill: kb")).toBe("launched");
    expect(skillLine('Skill "code-review" launched (forked execution, running in the background).\n\nRunning…')).toBe(
      "launched in the background",
    );
    expect(toolResultText({ text: "Launching skill: kb", is_error: false }, "Skill")).toBe("launched");
    expect(toolResultText({ text: "<tool_use_error>Skill x is disabled</tool_use_error>", is_error: true }, "Skill")).toBe(
      "<tool_use_error>Skill x is disabled</tool_use_error>",
    );
    expect(toolInputText("Skill", { skill: "kb", args: "search for **DNS**" })).toBe("Runs skill kb\nsearch for DNS");
  });

  it("a task update lists what it changes, its description last", () => {
    expect(taskUpdateBody({ taskId: "3", addBlockedBy: ["1", "2"] })).toBe("Updates task #3\n\n**Blocked by** #1, #2");
    expect(taskUpdateBody({ taskId: "2", status: "in_progress", description: "BLOCKED: 500" })).toBe(
      "Updates task #2\n\n**Status** `in_progress`\n\nBLOCKED: 500",
    );
    expect(toolResultText({ text: "Updated task #1 status", is_error: false }, "TaskUpdate")).toBe("Updated task #1 status");
  });

  it("rows name the task by its subject or by what it runs, with its status and id", () => {
    const names = { background: new Map([["bx5mipx18", "Probe the LB"]]), tasks: new Map([["1", "Explore context"]]) };
    expect(taskRow("TaskUpdate", { taskId: "1", status: "completed" }, null, names)).toEqual({
      header: "#1 Explore context",
      status: "completed",
      chips: [],
    });
    expect(taskRow("TaskUpdate", { taskId: "9", addBlockedBy: ["1"] }, null, names)).toEqual({
      header: "#9",
      status: null,
      chips: ["blocked by #1"],
    });
    expect(taskRow("TaskGet", { taskId: "1" }, null, names)?.header).toBe("#1 Explore context");
    expect(taskRow("TaskCreate", { subject: "s" }, "Task #4 created successfully: s", names)?.chips).toEqual(["#4"]);
    const record = "<retrieval_status>timeout</retrieval_status>\n\n<task_id>bx5mipx18</task_id>\n\n<task_type>local_bash</task_type>\n\n<status>running</status>";
    expect(taskRow("TaskOutput", { task_id: "bx5mipx18" }, record, names)).toEqual({
      header: "Probe the LB",
      status: "running",
      chips: ["bx5mipx18"],
    });
    expect(taskRow("TaskStop", { task_id: "unknown1" }, null, names)).toEqual({ header: null, status: null, chips: [] });
    expect(taskRow("Bash", {}, null, names)).toBeNull();
  });

  it("a TaskOutput record reads as its headline, over the task's output when it has one", () => {
    const waiting = "<retrieval_status>timeout</retrieval_status>\n\n<task_id>b1</task_id>\n\n<task_type>local_bash</task_type>\n\n<status>running</status>";
    expect(taskOutputLine(parseTaskOutput(waiting)!)).toBe("shell command · running · stopped waiting");
    expect(toolResultText({ text: waiting, is_error: false }, "TaskOutput")).toBe("shell command · running · stopped waiting");
    const done = "<retrieval_status>success</retrieval_status>\n\n<task_id>b2</task_id>\n\n<task_type>local_bash</task_type>\n\n<status>completed</status>\n\n<exit_code>0</exit_code>\n\n<output>\nline one\nline two\n</output>";
    expect(toolResultText({ text: done, is_error: false }, "TaskOutput")).toBe("shell command · completed · exit 0\n\nline one\nline two");
    expect(taskOutputBody({ task_id: "b1", block: true, timeout: 120000 })).toBe("Waits up to 2m for task `b1`");
    expect(taskOutputBody({ task_id: "b1", block: false, timeout: 5000 })).toBe("Reads task `b1` without waiting");
  });

  it("TaskCreate, TaskList and TaskGet read as what they did", () => {
    expect(toolResultText({ text: "Task #1 created successfully: Explore", is_error: false }, "TaskCreate")).toBe("created #1");
    expect(toolInputText("TaskCreate", { subject: "Explore", description: "Read the **spec**" })).toBe(
      "Creates task Explore\nRead the spec",
    );
    expect(toolResultText({ text: "No tasks found", is_error: false }, "TaskList")).toBe("No tasks found");
    expect(toolInputText("TaskList", {})).toBe("Lists the session's tasks");
    expect(toolInputText("TaskGet", { taskId: "3" })).toBe("Reads task #3");
  });

  it("a stop's receipt reads as one line", () => {
    const receipt = JSON.stringify({ message: "Successfully stopped task: b28f2owu2 (tail -F log)", task_id: "b28f2owu2" });
    expect(taskStopLine(receipt)).toBe("stopped");
    expect(taskStopLine(JSON.stringify({ message: "Task b1 is not running" }))).toBe("Task b1 is not running");
    expect(toolInputText("TaskStop", { task_id: "b28f2owu2" })).toBe("Stops task b28f2owu2");
  });
});

describe("Antigravity's task tools", () => {
  const names = { background: new Map([["task-8", "Build in the background"]]), tasks: new Map<string, string>() };

  it("says what a manage_task call does to which task, naming it by what it runs", () => {
    expect(manageTaskBody({ Action: "kill", TaskId: "task-8" })).toBe("Stops task `task-8`");
    expect(manageTaskBody({ Action: "list" })).toBe("Lists the background tasks");
    expect(manageTaskBody({ Action: "send_input", TaskId: "task-8", Input: "y" })).toBe("Sends input to task `task-8`\n\n```\ny\n```");
    expect(manageTaskBody({})).toBeNull();
    expect(taskRow("manage_task", { Action: "status", TaskId: "task-8" }, null, names)).toEqual({
      header: "Build in the background",
      status: null,
      chips: ["task-8"],
    });
  });

  it("says when a schedule fires and what it delivers", () => {
    expect(scheduleBody({ DurationSeconds: 120, Prompt: "Check CI" })).toBe("Fires in 2m\n\nCheck CI");
    expect(scheduleBody({ CronExpression: "*/5 * * * *", MaxIterations: 3, Prompt: "Poll" })).toBe(
      "Fires on cron `*/5 * * * *`, at most 3 times\n\nPoll",
    );
    expect(scheduleBody({})).toBeNull();
  });

  it("shows update_steps as a checklist, headed by the step under way", () => {
    const input = {
      steps: [
        { title: "Read the parser", status: "done" },
        { title: "Fix the loop", status: "in_progress" },
        { title: "Run the tests", status: "pending" },
        { title: "Bench", status: "skipped" },
      ],
    };
    expect(updateStepsBody(input)).toBe("- ✓ Read the parser\n- ▸ **Fix the loop**\n- ○ Run the tests\n- – Bench *(skipped)*");
    expect(taskRow("update_steps", input, null, names)).toEqual({ header: "Fix the loop", status: null, chips: ["1/4 done"] });
    expect(updateStepsBody({ steps: [] })).toBeNull();
  });
});
