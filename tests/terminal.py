"""Exercise the actual reader binary under a PTY, with isolated local sources."""
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import tempfile
import unittest

import pexpect

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "target/release/reader"
MATCH = "Unique visible paragraph which extends far beyond the edges of the source pane"


def write(path, text, executable=False):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    if executable:
        path.chmod(0o755)


def lines(*items):
    return "".join(json.dumps(i) + "\n" for i in items)


def codex(text, phase="final_answer"):
    return dict(type="response_item", payload=dict(role="assistant", phase=phase,
                content=[dict(type="output_text", text=text)]))


class Reader(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = h = Path(tmp.name)
        self.env = dict(HOME=str(h), XDG_RUNTIME_DIR=str(h), PATH=f"{h}/bin:/usr/bin:/bin", TERM="xterm-256color",
                        LANG="C.UTF-8", MATCH=MATCH, APP="codex", TMUX_PANE="%42")
        write(h / "bin/tmux", """#!/bin/sh
case $1 in
display-message) printf '99999999\\t%s\\t%s\\n' "$APP" "$HOME";;
capture-pane) echo "$MATCH";;
*) exit 1;;
esac
""", True)
        write(h / "bin/wl-copy", '#!/bin/sh\ncat > "$HOME/copied"\n', True)
        write(h / "bin/wl-paste", '#!/bin/sh\ncat "$HOME/copied"\n', True)

    def spawn(self, *args, pipe=False):
        if pipe:
            program, args = "/bin/sh", ["-c", 'printf "from a pipeline" | "$1"', "sh", str(BIN)]
        else:
            program = str(BIN)
        p = pexpect.spawn(program, list(args), cwd=self.home, env=self.env,
                          timeout=3, encoding="utf-8", dimensions=(24, 96))
        p.delaybeforesend = 0.005
        self.addCleanup(p.close)
        return p

    def quit(self, p):
        p.send("q")
        p.expect_exact("\x1b[?1049l")
        p.expect(pexpect.EOF)
        p.close()
        self.assertEqual(p.exitstatus, 0)

    def transcript(self, name, answer):
        f = self.home / f".codex/sessions/2026/06/01/rollout-{name}.jsonl"
        meta = dict(type="session_meta", payload=dict(id=name, cwd=str(self.home), source="cli"))
        write(f, lines(meta, codex("Prior response"), codex(answer), codex("PRIVATE", "commentary")) + '{"type":')
        return f

    def test_codex_match_history_refresh_and_picker(self):
        f = self.transcript("one", MATCH)
        self.transcript("two", "Other project work")
        p = self.spawn("--pane", "%42")
        p.expect_exact("Unique visible")
        p.expect_exact("2/2")
        p.send("[")
        p.expect_exact("Prior response")
        p.send("]")
        p.expect_exact("Unique visible")
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home / "copied").read_text(), MATCH)
        write(f, f.read_text() + "\n" + lines(codex("New reply")))
        p.send("r")
        p.expect_exact("New reply")
        p.send("s")
        p.expect_exact("Read from")
        p.send("G\r")
        p.expect_exact("Unique visible")
        self.quit(p)

    def test_ambiguous_and_pane(self):
        self.transcript("alpha", MATCH)
        self.transcript("bravo", MATCH)
        p = self.spawn()
        p.expect_exact("Read from")
        p.expect_exact("Pane + scrollback")
        p.send("Gk\r")
        p.expect_exact("Unique visible")
        p.expect_exact("raw")
        self.quit(p)

    def test_claude(self):
        self.env["APP"] = "claude"
        name = re.sub("[^a-zA-Z0-9]", "-", str(self.home))
        msg = dict(type="assistant", cwd=str(self.home),
                   message=dict(id="ABC", stop_reason="end_turn", content=[
                       dict(type="thinking", text="PRIVATE"), dict(type="text", text=MATCH)]))
        write(self.home / f".claude/projects/{name}/one.jsonl",
              lines(msg, {**msg, "isSidechain": True}, {**msg, "message": dict(stop_reason="tool_use")}))
        p = self.spawn()
        p.expect_exact("Unique visible")
        self.assertNotIn("PRIVATE", p.before)
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home / "copied").read_text(), MATCH)
        self.quit(p)

    def test_opencode_read_only_wal(self):
        self.env["APP"] = "opencode"
        path = self.home / ".local/share/opencode/opencode.db"
        path.parent.mkdir(parents=True)
        db = sqlite3.connect(path)
        self.addCleanup(db.close)
        db.executescript("""
        PRAGMA journal_mode=WAL;
        CREATE TABLE session_v2(id,title,directory,parent_id,time_archived,time_updated);
        CREATE TABLE session_message(session_id,type,seq,data);
        """)
        db.execute("INSERT INTO session_v2 VALUES ('one','test',?,NULL,NULL,100)", (str(self.home),))
        for seq, finish in enumerate(("stop", "tool-calls", None)):
            data = dict(time=dict(completed=1), finish=finish,
                        content=[dict(type="reasoning", text="PRIVATE"),dict(type="text", text=MATCH if not seq else "PRIVATE")])
            db.execute("INSERT INTO session_message VALUES ('one','assistant',?,?)", (seq, json.dumps(data)))
        db.commit()
        before = db.execute("pragma data_version").fetchone()
        p = self.spawn()
        p.expect_exact("Unique visible")
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home / "copied").read_text(), MATCH)
        self.quit(p)
        self.assertEqual(db.execute("pragma data_version").fetchone(), before)

    def test_codex_legacy_and_modern_events(self):
        f = self.transcript("indexed", MATCH)
        event = dict(type="event_msg", payload=dict(type="task_complete", last_agent_message=MATCH))
        early = dict(type="event_msg", payload=dict(type="task_complete", last_agent_message="Legacy reply"))
        write(f, lines(early, codex(MATCH), event))
        db = sqlite3.connect(self.home / ".codex/state_5.sqlite")
        db.execute("CREATE TABLE threads(id, rollout_path, title, cwd, archived, agent_role, updated_at)")
        db.execute("INSERT INTO threads VALUES ('one',?,'test',?,0,NULL,1)", (str(f), str(self.home)))
        db.commit()
        db.close()
        p = self.spawn()
        p.expect_exact("Unique visible")
        p.expect_exact("2/2")
        p.send("[")
        p.expect_exact("Legacy reply")
        self.quit(p)

    def test_legacy_opencode(self):
        self.env["APP"] = "opencode"
        path = self.home / ".local/share/opencode/opencode.db"
        path.parent.mkdir(parents=True)
        db = sqlite3.connect(path)
        db.executescript("""
        CREATE TABLE session(id,title,directory,parent_id,time_archived,time_updated);
        CREATE TABLE message(id,session_id,data,time_created);
        CREATE TABLE part(id,message_id,data);
        """)
        db.execute("INSERT INTO session VALUES ('one','legacy',?,NULL,NULL,100)", (str(self.home),))
        data = dict(role="assistant", finish="stop", time=dict(completed=10))
        db.execute("INSERT INTO message VALUES ('m','one',?,10)", (json.dumps(data),))
        for i, kind in enumerate(("reasoning", "text", "tool", "text")):
            data = dict(type=kind, text={1: MATCH, 3: "Second part"}.get(i, "PRIVATE"))
            db.execute("INSERT INTO part VALUES (?,'m',?)", (i, json.dumps(data)))
        db.commit()
        db.close()
        p = self.spawn()
        p.expect_exact("Unique visible")
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home / "copied").read_text(), MATCH + "\n\nSecond part")
        self.quit(p)

    def test_diff_and_unicode(self):
        result = subprocess.run([BIN, "--print"], env=self.env,
                                input="diff --git a/x b/x\n- old\n+ new\n", capture_output=True,
                                check=True, text=True)
        self.assertEqual(result.stdout, "diff --git a/x b/x\n- old\n+ new\n")
        write(self.home / "wide.md", "你好   世界\n\nA\u0301 and café.\n")
        p = self.spawn("wide.md")
        p.expect_exact("你好")
        p.send("/café\r")
        p.expect_exact("café")
        self.quit(p)

    def test_conflict_leaves_config_untouched(self):
        h = self.home
        write(h / ".config/tmux/tmux.conf", "bind-key v display-message existing\n")
        write(h / ".config/hypr/UserConfigs/WindowRules.conf", "# keep me\n")
        r = subprocess.run([ROOT / "install.sh"], env=self.env, capture_output=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(b"already configured", r.stderr)
        self.assertFalse((h / ".local/bin/reader").exists())
        self.assertEqual((h / ".config/hypr/UserConfigs/WindowRules.conf").read_text(), "# keep me\n")

    def test_plain_pipe(self):
        p = self.spawn(pipe=True)
        p.expect_exact("from a pipeline")
        self.quit(p)

    def test_keyboard_resize_and_search(self):
        f = self.home / "example.md"
        write(f, "# Heading\n\n" + "Ordinary text.\n\n" * 40 + "Final paragraph\n")
        p = self.spawn(str(f))
        p.expect_exact("Heading")
        p.send("f")
        p.expect_exact("focus")
        p.send("/final\r")
        p.expect_exact("Final")
        p.send("m")
        p.expect_exact("# Heading")
        p.setwinsize(15, 29)
        p.expect_exact("# Heading")
        p.send("?")
        p.expect_exact("keyboard")
        p.send(" ")
        p.expect_exact("# Heading")
        self.quit(p)

    def test_focus_centers_and_moves(self):
        f = self.home / "test.md"
        write(f, "First\n\nSecond\n\nThird")
        p = self.spawn(str(f))
        p.expect_exact("First")
        p.send("f")
        # Center of a 24x96 display with 76 columns, including first and last.
        for key, word in [("", "First"), ("j", "Second"), ("\x1b[B", "Third"),
                          ("k", "Second"), ("\x1b[<64;10;10M", "First"),
                          ("\x1b[<65;10;10M", "Second")]:
            if key:
                p.send(key)
            p.expect_exact("\x1b[12;11H\x1b[0;38;5;253m" + word)
            p.expect_exact("focus")
        self.assertIn("\x1b[0;38;5;240mThird",p.before)
        self.quit(p)

    def test_long_focus_block(self):
        f = self.home / "long.md"
        write(f, "\n".join(f"row-{i}" for i in range(32)))
        p = self.spawn(str(f))
        p.expect_exact("row-0")
        p.send("mf")
        p.expect_exact("focus")
        for key, n in (("j", 10), ("j", 20), ("k", 10)):
            p.send(key)
            p.expect_exact(f"\x1b[8;11H\x1b[0;38;5;253mrow-{n}")
        self.quit(p)

    def test_match_visible_prompt_without_leaking_it(self):
        self.env["MATCH"] = "Explain the most recent change"
        for n in range(12):
            self.transcript(str(n), f"Different answer {n}")
        f = self.transcript("right", "Correct chat")
        write(f, f.read_text() + "\n" + lines(dict(type="response_item", payload=dict(
            role="user", content=[dict(type="input_text", text=self.env["MATCH"])]))))
        p = self.spawn()
        p.expect_exact("Correct chat")
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home / "copied").read_text(), "Correct chat")
        self.quit(p)

    def test_match_across_long_tool_output(self):
        f = self.transcript("large", MATCH)
        with f.open("a") as stream:
            stream.write("\n" + lines(dict(type="function_call_output", output="x" * 2_300_000)))
        p = self.spawn()
        p.expect_exact("Unique visible")
        self.quit(p)

    def test_background_review_is_excluded(self):
        chat = self.transcript("chat", MATCH)
        review = self.transcript("review", MATCH)
        db = sqlite3.connect(self.home / ".codex/state_5.sqlite")
        db.execute("CREATE TABLE threads(id,rollout_path,title,cwd,archived,agent_role,updated_at,thread_source,source)")
        for f, kind in [(review,"guardian_review"), (chat,"user")]:
            db.execute("INSERT INTO threads VALUES (?,?,?,?,0,NULL,1,?,?)",
                       (f.stem,str(f),kind,str(self.home),kind,"cli"))
        db.commit()
        db.close()
        p = self.spawn()
        p.expect_exact("Unique visible")
        p.send("s")
        p.expect_exact("Clipboard")
        self.assertNotIn("guardian_review",p.before)
        p.send("q")
        p.expect_exact("Unique visible")
        self.quit(p)

    def test_desktop_launch_modes(self):
        write(self.home / "bin/kitty", '#!/bin/sh\nprintf "%s\\n" "$@" > "$HOME/launch"\n', True)
        for desktop, option, expected in [
            ("ubuntu:GNOME", "--float", "normal"), ("KDE", "--float","normal"),
            ("sway", "--float","fullscreen"), ("Hyprland","--window","normal"),
            ("GNOME","--fullscreen","fullscreen"), ("unknown","--float","normal")]:
            env=dict(self.env, XDG_CURRENT_DESKTOP=desktop, DISPLAY=":123")
            subprocess.run([BIN, option, "--pick"],env=env,check=True)
            args=(self.home / "launch").read_text().splitlines()
            self.assertIn("--start-as=" + expected,args)
            self.assertEqual(args[-1], "--pick")

    def test_standalone_install(self):
        subprocess.run([ROOT/"install.sh","--standalone"],env=self.env,check=True,stdout=subprocess.PIPE)
        self.assertTrue((self.home/".local/bin/reader").is_file())
        self.assertFalse((self.home/".config/tmux").exists())
        self.assertFalse((self.home/".config/hypr").exists())

    def test_x11_clipboard(self):
        self.env["DISPLAY"]=":123"
        write(self.home/"bin/xclip", '#!/bin/sh\ncase $3 in -out) echo "X11 test";; -in) cat > "$HOME/copied";; esac\n',True)
        p=self.spawn("--clipboard")
        p.expect_exact("X11 test")
        p.send("y")
        p.expect_exact("Copied")
        self.assertEqual((self.home/"copied").read_text(),"X11 test\n")
        self.quit(p)

    def test_install_and_launch(self):
        h = self.home
        write(h / ".config/tmux/tmux.conf", "# keep me\n")
        write(h / ".config/hypr/UserConfigs/WindowRules.conf", "# keep me\n")
        write(h / "bin/kitty", '#!/bin/sh\nprintf "%s\\n" "$@" > "$HOME/launch"\n', True)
        write(h / "bin/Hyprland", "#!/bin/sh\necho config ok\n", True)
        self.env.update(WAYLAND_DISPLAY="wayland-test", HYPRLAND_INSTANCE_SIGNATURE="test")
        for _ in range(2):
            subprocess.run([ROOT / "install.sh"], env=self.env, check=True, stdout=subprocess.PIPE)
        for f in (h / ".config/tmux/tmux.conf", h / ".config/hypr/UserConfigs/WindowRules.conf"):
            self.assertTrue(f.read_text().startswith("# keep me"))
            self.assertEqual(f.read_text().count("/reader/reader."), 1)
        subprocess.run([h / ".local/bin/reader", "--float", "--pane", "%42"], env=self.env, check=True)
        args = (h / "launch").read_text().splitlines()
        self.assertIn("zen-reader", args)
        self.assertIn("--start-as=fullscreen",args)
        self.assertEqual(args[-2:], ["--pane", "%42"])


if __name__ == "__main__":
    unittest.main()
