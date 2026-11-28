.pragma library

// Logik des Widgets ohne Oberfläche, damit sie sich mit Node testen lässt (../tests).
// Die Texte stammen aus Vault und Kalender, also auch von anderen: hier begrenzen, anzeigen nur als PlainText.

var MAX_INPUT = 2 * 1024 * 1024
var MAX_ITEMS = 200
var MAX_TEXT = 200

// Ohne Anzeige und Session-Bus: Tasker.md vor der Kommandozeile (bis 24.11.2026) kennt `today` nicht und
// würde sonst bei jeder Abfrage sein Fenster öffnen. So bricht es gleich mit OUTDATED ab.
// `timeout` beendet hängende Aufrufe und meldet ein fehlendes Programm mit MISSING.
var OUTDATED = 101
var MISSING = 127

function command(scope) {
  var cmd = ["timeout", "-k", "2", "15", "env", "-u", "DISPLAY", "-u", "WAYLAND_DISPLAY",
    "GDK_BACKEND=x11", "DBUS_SESSION_BUS_ADDRESS=disabled:", "tasker-md", "today", "--json"]
  return scope === "work" || scope === "private" ? cmd.concat(["--scope", scope]) : cmd
}

function errorKey(exitCode) {
  if (exitCode === MISSING) return "error.missing"
  if (exitCode === OUTDATED) return "error.outdated"
  return "error.failed"
}

function text(value) {
  var s = typeof value === "string" ? value.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, " ").trim() : ""
  return s.length > MAX_TEXT ? s.substring(0, MAX_TEXT - 1) + "…" : s
}

function time(value) {
  return typeof value === "string" && /^([01]\d|2[0-3]):[0-5]\d$/.test(value) ? value : ""
}

function date(value) {
  return typeof value === "string" && /^\d{4}-\d{2}-\d{2}$/.test(value) ? value : ""
}

function list(value) {
  return Array.isArray(value) ? value.slice(0, MAX_ITEMS).filter(function(v) { return v && typeof v === "object" }) : []
}

function pad(n) {
  return (n < 10 ? "0" : "") + n
}

function dayKey(d) {
  return d.getFullYear() + "-" + pad(d.getMonth() + 1) + "-" + pad(d.getDate())
}

function timeKey(d) {
  return pad(d.getHours()) + ":" + pad(d.getMinutes())
}

// Ende eines Zeitblocks, höchstens bis Mitternacht: Uhrzeiten werden als Text verglichen.
function endTime(start, minutes) {
  if (!start || typeof minutes !== "number" || !(minutes > 0)) return ""
  var total = parseInt(start.substring(0, 2), 10) * 60 + parseInt(start.substring(3), 10) + Math.floor(minutes)
  return total >= 1440 ? "24:00" : pad(Math.floor(total / 60)) + ":" + pad(total % 60)
}

function task(ref, today) {
  var t = ref && ref.task && typeof ref.task === "object" ? ref.task : {}
  var due = date(t.due)
  return {
    title: text(t.description),
    note: text(ref ? ref.noteName : ""),
    due: due,
    overdue: due !== "" && due < today,
    blocked: !!ref && ref.blocked === true
  }
}

// Ergebnis von `tasker-md today --json`, oder null bei unbrauchbarer Ausgabe
function parse(raw) {
  if (typeof raw !== "string" || raw.length > MAX_INPUT) return null
  var data
  try { data = JSON.parse(raw) } catch (e) { return null }
  if (!data || typeof data !== "object" || !date(data.today)) return null

  var today = data.today
  var toTask = function(ref) { return task(ref, today) }
  var agenda = []
  list(data.events).forEach(function(e) {
    var start = e.allDay === true ? "" : time(e.start)
    var end = start ? time(e.end) : ""
    agenda.push({ start: start, end: end && end < start ? "24:00" : end, title: text(e.title), block: false })
  })
  var blockTasks = []
  list(data.blocks).forEach(function(b) {
    var info = b.block && typeof b.block === "object" ? b.block : {}
    var start = time(info.start)
    var t = toTask(b.task)
    blockTasks.push(t)
    agenda.push({ start: start, end: endTime(start, info.minutes), title: t.title, block: true })
  })
  // Ganztägiges (leere Uhrzeit) steht vorn
  agenda.sort(function(a, b) { return a.start < b.start ? -1 : a.start > b.start ? 1 : 0 })

  var result = {
    today: today,
    agenda: agenda,
    inProgress: list(data.inProgress).map(toTask),
    scheduled: list(data.scheduled).map(toTask),
    due: list(data.due).map(toTask),
    important: list(data.important).map(toTask)
  }
  // „Wichtig“ ist nicht für heute eingeplant und zählt deshalb nicht mit
  var open = blockTasks.concat(result.inProgress, result.scheduled, result.due)
  result.open = open.length
  result.overdue = open.filter(function(t) { return t.overdue }).length
  return result
}

function isPast(item, now) {
  if (!item.start) return false
  return item.end ? item.end <= now : item.start < now
}

// Laufender oder nächster Eintrag mit Uhrzeit, sonst null
function next(agenda, now) {
  for (var i = 0; i < agenda.length; i++)
    if (agenda[i].start && !isPast(agenda[i], now)) return agenda[i]
  return null
}

function timeRange(item) {
  return item.end ? item.start + "–" + item.end : item.start
}
