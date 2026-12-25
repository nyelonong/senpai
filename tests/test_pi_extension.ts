import assert from "node:assert/strict";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test, { type TestContext } from "node:test";
import senpai from "../integrations/pi/index.ts";

type Event = Record<string, unknown>;
type Handler = (event: Event, ctx: unknown) => unknown;
type Answers = { guard?: string; hook?: string; report?: string };

function setup(t: TestContext, { guard = "echo '{}'", hook = "echo '{}'", report = "echo '{}'" }: Answers = {}, { hasUI = true, confirm = false, folder = "bin" } = {}) {
	const home = mkdtempSync(join(tmpdir(), "senpai-pi-"));
	const { HOME, PATH } = process.env;
	Object.assign(process.env, { HOME: home, PATH: `${join(home, "bin")}:/usr/bin:/bin` });
	t.after(() => {
		Object.assign(process.env, { HOME, PATH });
		rmSync(home, { recursive: true, force: true });
	});
	mkdirSync(join(home, folder), { recursive: true });
	const program = join(home, folder, "senpai");
	const answer = (words: string, name: string, script: string) => `"${words}") { cat; echo; } >> '${home}/${name}'; ${script};;\n`;
	writeFileSync(program, `#!/bin/sh\ncase "$*" in\n${answer("guard pi", "guard", guard)}${answer("session hook pi", "hook", hook)}${answer("session report pi", "report", report)}*) exit 9;;\nesac\n`);
	chmodSync(program, 0o755);

	const handlers = new Map<string, Handler>();
	const sent: Array<{ content: string; options: unknown }> = [];
	const asked: string[] = [];
	const warned: string[] = [];
	senpai({
		on: (name: string, handler: Handler) => handlers.set(name, handler),
		sendMessage: (message: { content: string }, options: unknown) => sent.push({ content: message.content, options }),
	} as never);
	const usage: { percent: number | null } = { percent: 61 };
	const ctx = {
		cwd: "/repo",
		hasUI,
		isIdle: () => true,
		sessionManager: { getSessionId: () => "p1" },
		getContextUsage: () => usage,
		ui: {
			confirm: async (title: string, text: string) => { asked.push(`${title} ${text}`); return confirm; },
			notify: (text: string) => { warned.push(text); },
		},
	};
	const events = (name: string): Event[] => {
		const path = join(home, name);
		return existsSync(path) ? readFileSync(path, "utf8").trim().split("\n").map((line) => JSON.parse(line)) : [];
	};
	return { home, program, sent, asked, warned, usage, events, emit: async (name: string, event: Event = {}) => handlers.get(name)!(event, ctx) };
}

const push = { toolName: "bash", input: { command: "git push" } };
const question = { guard: `echo '{"ask":"it is in ask_before"}'` };

test("a refused question blocks the command, and an approved one runs it", async (t) => {
	const refused = setup(t, question);
	assert.deepEqual(await refused.emit("tool_call", push), { block: true, reason: "the person did not approve this command: it is in ask_before" });
	assert.match(refused.asked[0], /git push[\s\S]*it is in ask_before/);
	assert.deepEqual(refused.events("guard"), [{ event: "tool_call", session: "p1", cwd: "/repo", tool: "bash", input: { command: "git push" } }]);
	const approved = setup(t, question, { confirm: true });
	assert.equal(await approved.emit("tool_call", push), undefined);
});

test("a session without a UI blocks the command", async (t) => {
	const { emit, asked } = setup(t, question, { hasUI: false, confirm: true });
	assert.equal(((await emit("tool_call", push)) as { block: boolean }).block, true);
	assert.deepEqual(asked, []);
});

test("a command that is not listed runs without a question, and other tools are not checked", async (t) => {
	const { emit, asked, events } = setup(t);
	assert.equal(await emit("tool_call", push), undefined);
	assert.equal(await emit("tool_call", { toolName: "read", input: { path: "a" } }), undefined);
	assert.deepEqual([asked, events("guard").length], [[], 1]);
});

test("a senpai that fails, answers nothing or is missing asks before a command", async (t) => {
	for (const guard of ["exit 3", "true", "kill -9 $$", undefined]) {
		const { emit, asked, program } = setup(t, { guard });
		if (!guard) rmSync(program);
		assert.equal(((await emit("tool_call", push)) as { block: boolean }).block, true);
		assert.match(asked[0], /senpai could not check this command/);
	}
});

test("a session hook that fails only warns", async (t) => {
	const { emit, warned, sent } = setup(t, { hook: "exit 1" });
	await emit("session_start", { reason: "startup" });
	assert.equal(warned.length, 1);
	assert.match(warned[0], /^senpai session hook: /);
	assert.deepEqual(sent, []);
	assert.equal(await emit("tool_call", push), undefined);
});

test("the task is in the session before the start and compaction handlers finish", async (t) => {
	const { emit, sent, events } = setup(t, { hook: `echo '{"context":"the task"}'` });
	await emit("session_start", { reason: "startup" });
	await emit("session_compact", { reason: "threshold" });
	assert.deepEqual(sent, [1, 2].map(() => ({ content: "the task", options: { deliverAs: "steer" } })));
	assert.deepEqual(events("hook").map((event) => [event.event, event.session, event.reason]), [["session_start", "p1", "startup"], ["session_compact", "p1", undefined]]);
});

test("the percentage goes along, and is left out while Pi does not know it", async (t) => {
	const { emit, events, usage } = setup(t);
	const result = { toolName: "bash", input: { command: "ls" } };
	await emit("tool_result", result);
	usage.percent = null;
	await emit("tool_result", result);
	assert.deepEqual(events("hook").map((event) => event.percent), [61, undefined]);
});

test("the state of the session is reported, and a failure stays silent", async (t) => {
	const { emit, events, warned } = setup(t, { report: "exit 1" });
	await emit("session_shutdown", { reason: "quit" });
	assert.deepEqual(events("report"), [{ event: "session_shutdown", session: "p1", cwd: "/repo", reason: "quit" }]);
	assert.deepEqual(warned, []);
});

test("senpai outside PATH is found where cargo or its own installer puts it", async (t) => {
	for (const folder of [".cargo/bin", ".local/bin"]) {
		const { emit, asked } = setup(t, question, { folder });
		await emit("tool_call", push);
		assert.match(asked[0], /it is in ask_before/);
	}
});
