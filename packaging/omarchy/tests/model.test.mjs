// Tests für die Logik des Omarchy-Widgets: npm run test:widget
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import vm from "node:vm";

const dir = new URL("../md.tasker.today/", import.meta.url);
const read = (name) => readFileSync(new URL(name, dir), "utf8");
const Model = vm.createContext({});
vm.runInContext(read("Model.js").replace(".pragma library", ""), Model);
// Objekte aus dem vm-Kontext haben andere Prototypen, deshalb über JSON vergleichen
const plain = (v) => JSON.parse(JSON.stringify(v));

const ref = (description, extra = {}, blocked = false) => ({ noteName: "Gartenhaus", blocked, task: { description, due: null, ...extra } });
const day = (extra = {}) => JSON.stringify({ today: "2026-11-28", events: [], blocks: [], inProgress: [], scheduled: [], due: [], important: [], ...extra });

test("zählt offene und überfällige Aufgaben, Wichtiges nicht", () => {
  const p = Model.parse(day({
    blocks: [{ block: { start: "14:00", minutes: 90 }, task: ref("Block", { due: "2026-11-01" }) }],
    inProgress: [ref("In Arbeit")],
    scheduled: [ref("Geplant", { due: "2026-11-28" })],
    due: [ref("Fällig", { due: "2026-11-13" })],
    important: [ref("Wichtig", { due: "2026-01-01" })],
  }));
  assert.equal(p.open, 4);
  assert.equal(p.overdue, 2, "heute fällig ist nicht überfällig");
});

test("sortiert den Zeitplan und findet den nächsten Eintrag", () => {
  const p = Model.parse(day({
    events: [
      { title: "Zahnarzt", start: "16:30", end: "17:15", allDay: false },
      { title: "Müllabfuhr", start: null, end: null, allDay: true },
      { title: "Daily", start: "09:00", end: "09:15", allDay: false },
    ],
    blocks: [{ block: { start: "14:00", minutes: 90 }, task: ref("Konzept") }],
  }));
  assert.deepEqual(plain(p.agenda.map((a) => a.title)), ["Müllabfuhr", "Daily", "Konzept", "Zahnarzt"]);
  assert.equal(Model.timeRange(p.agenda[2]), "14:00–15:30");
  assert.equal(Model.next(p.agenda, "15:29").title, "Konzept", "läuft noch");
  assert.equal(Model.next(p.agenda, "15:30").title, "Zahnarzt");
  assert.equal(Model.next(p.agenda, "18:00"), null, "Ganztägiges ist kein nächster Termin");
});

test("Termine über Mitternacht bleiben bis Tagesende aktuell", () => {
  assert.equal(Model.endTime("23:30", 90), "24:00");
  const p = Model.parse(day({ events: [{ title: "Nachtzug", start: "22:00", end: "06:00", allDay: false }] }));
  assert.equal(Model.next(p.agenda, "23:59").title, "Nachtzug");
});

test("verträgt unbrauchbare und übergroße Daten", () => {
  for (const raw of ["", "kein JSON", "null", "[]", "{}", '{"today":"morgen"}', undefined, " ".repeat(Model.MAX_INPUT + 1)])
    assert.equal(Model.parse(raw), null);
  const p = Model.parse(day({
    events: [null, 5, { title: 7, start: "25:99" }],
    blocks: [{}, { block: { start: "x", minutes: "viel" }, task: null }],
    scheduled: Array.from({ length: 300 }, () => ref("x".repeat(5000))),
    due: "keine Liste",
  }));
  assert.equal(p.scheduled.length, Model.MAX_ITEMS);
  assert.equal(p.scheduled[0].title.length, Model.MAX_TEXT);
  assert.ok(p.agenda.every((a) => a.start === "" && a.end === ""));
});

test("entfernt Steuerzeichen; Markup bleibt sichtbarer Text", () => {
  const img = '<img src="https://example.invalid/x">';
  assert.equal(Model.parse(day({ due: [ref(`${img}\u0000\n\u009bEnde`)] })).due[0].title, `${img} Ende`);
});

test("jeder Text im Panel ist PlainText, und der Tooltip enthält keine fremden Texte", () => {
  const qml = read("Panel.qml");
  // `Label` setzt PlainText selbst; jedes rohe Text-Element muss es auch tun
  const raw = [...qml.matchAll(/\bText \{([\s\S]{0,60})/g)];
  assert.ok(raw.length > 0);
  for (const [, body] of raw) assert.match(body, /^\s*textFormat: Text\.PlainText/);
  assert.match(qml, /component Label: Text \{\s*textFormat: Text\.PlainText/);
  const summary = qml.slice(qml.indexOf("property string counts"), qml.indexOf("function refresh"));
  assert.doesNotMatch(summary, /title|note/);
  assert.match(qml, /tooltipText: root\.summary/);
});

test("fragt ohne Anzeige und Bus ab, damit alte Versionen kein Fenster öffnen", () => {
  const cmd = plain(Model.command("all"));
  const program = cmd.indexOf("tasker-md");
  for (const arg of ["DISPLAY", "WAYLAND_DISPLAY", "GDK_BACKEND=x11", "DBUS_SESSION_BUS_ADDRESS=disabled:"])
    assert.ok(cmd.includes(arg) && cmd.indexOf(arg) < program, arg);
  assert.deepEqual(cmd.slice(program), ["tasker-md", "today", "--json"]);
  assert.deepEqual(plain(Model.command("work")).slice(-2), ["--scope", "work"]);
  assert.deepEqual(plain(Model.command("; rm -rf /")), cmd, "nur bekannte Bereiche");
  assert.deepEqual([101, 127, 1, 0].map((c) => Model.errorKey(c)), ["error.outdated", "error.missing", "error.failed", "error.failed"]);
});

test("Übersetzungen sind vollständig", () => {
  const en = JSON.parse(read("i18n/en.json"));
  const de = JSON.parse(read("i18n/de.json"));
  assert.deepEqual(Object.keys(de).sort(), Object.keys(en).sort());
  const used = [...(read("Panel.qml") + read("Model.js")).matchAll(/(?:strings\.tn?\(|return )"([a-zA-Z.]+)"/g)].map((m) => m[1]);
  assert.ok(used.length > 10);
  for (const key of used) assert.ok(key in en, key);
});
