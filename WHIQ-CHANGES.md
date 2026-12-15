# WHIQ changes to GridCraft

This is the White Hat IQ fork of GridCraft (branch `whiq`). The platform runs `gridcraft-cli mcp`
headless, one process per caller and document, behind a supervisor, with the read and write roots
set to the chat's folder and the author set to the caller. Its agents are LLMs in long unattended
runs, so the rule for every tool is **no dead stops**: every limit is a recoverable answer, never a
failure. Each entry says what changed, why, and how it is tested.

Upstream code is changed in place only where the fork has to hook in; nothing is reformatted, so
upstream merges stay possible.

## 1. Paths, saves and annotations

- **Path confinement** — `crates/engine/src/file_access.rs`, ported from WordCraft's
  `file_access`. `gridcraft-cli mcp --automation-read-root DIR --automation-write-root DIR`
  confines every file the headless server's commands read or write: paths are made absolute,
  links followed (a symlink out of the root is refused, a dangling link too), compared by whole
  components; read and write access are separate. Every engine file access goes through
  `io::read_file` / `io::write_file`, which check the roots (the system spelling word list is read
  `unconfined`, it is the app's own file). Relative paths resolve inside the root of their kind,
  not the working directory. With `--connect` (a running app) the roots are refused, like in
  WordCraft.
  Tests: `file_access::tests::*` (inside/outside, prefix siblings, `..`, links, scopes, relative
  paths), `file_access::tests::commands_do_not_touch_the_file_system_themselves` (no `std::fs`
  outside `io.rs`), `gridcraft-mcp` `automation_roots_confine_the_headless_server`, and the stdio
  contract suite (`tests/mcp-contract`).
- **Atomic saves, never a silent overwrite** — `io::write_file` writes a temporary file, `fsync`s
  it, renames it into place and flushes the folder. With the keep-old policy on
  (`io::save_policy`, always on in `gridcraft-cli mcp`) an existing file is renamed
  `OLD_<name>` (then `OLD_<stem>-2.<ext>`…, an `OLD_` file is never replaced) before the new one
  takes its place, unless the call passes `overwrite: true` or the file is one this process saved
  itself earlier in the session (re-saving your own output replaces it; the customer's original is
  kept once as `OLD_`). Each rename is reported back to the caller. Upstream callers (desktop app,
  `gridcraft-cli run/convert`) keep upstream behaviour.
  Tests: `io::tests::keep_old_policy_renames_the_previous_file`,
  `io::tests::failed_save_leaves_no_temporary_file`, contract suite `old_rename`.
- **MCP annotations** — every tool now states `readOnlyHint` (only reads), `destructiveHint`
  (tools that overwrite or delete: `save_workbook`, `write_range`, `set_cell`, `execute_command`,
  `screenshot`…), `idempotentHint` and `openWorldHint`. Upstream said `destructiveHint: false`
  everywhere, `save_workbook` included. Test: `annotations_say_what_each_tool_does`.
- **`--author NAME`** on `gridcraft-cli mcp` sets the session's user name (comments, notes).

## 2. The "no dead stops" contract on the MCP server

Code: `crates/mcp/src/contract.rs` (error shape, forgiving inputs, trimming), `whiq.rs` (the
pipeline every `tools/call` goes through, `server_status`, `job_status`, error classification),
`runtime.rs` (the concurrent server `gridcraft-cli mcp` runs). Tests: `tests/mcp-contract/`
(`cargo test -p gridcraft-cli --test mcp_contract`, see section "Tests").

- **Error shape.** Every failed call is an `isError` result whose `structuredContent` is
  `{"error": {"code", "reason", "next_step", …}}` and whose text says the same. Codes:
  `invalid_argument` (with an example of good arguments), `not_found` (with `closest`: files next
  to a missing path, command ids, sheet names, tool names), `outside_root` (with the roots and the
  path to use instead), `busy` (`retry_after_ms`, `job_id`), `evicted` (`recovered_path`),
  `too_large`, `locked` (the file is open in another program; `retry_after_ms`), `disk_full`,
  `password_required`, `wrong_password`, `no_document`, `not_available`, `no_ui`,
  `internal_error`, `failed`. Argument problems are tool results the model sees, not JSON-RPC
  errors; protocol errors (bad JSON, unknown tool) carry the same object as `error.data`.
- **Nothing hangs.** One worker thread owns the document; the stdio loop reads requests on its own
  thread and never waits on it. A call arriving while another runs waits at most 300 ms, then
  answers `busy` with `retry_after_ms` and the running job's id. Every document call is a job: one
  still running after `--call-timeout-ms` (default 20 s) answers `{job_id, status: "running"}` and
  carries on; `job_status(job_id)` reports progress and keeps the result (it survives client
  timeouts). Long work starts as a job at once: `async: true` on any tool, opening a file over
  `--job-open-mb` (20), recalculating / exporting / rendering a workbook over `--job-cells`
  (250 000) cells. `server_status` and `job_status` are answered even mid-call.
- **Work is never lost.** After every call the worker publishes a snapshot of the document
  (`Arc<Workbook>`, so it costs nothing). It is written to
  `<name>.recovered-<YYYYMMDD-HHMMSS-mmm>.xlsx` inside the write root when the document is
  evicted (`--evict-idle-secs N` without calls, or the process over `--max-memory-mb`), when a
  call panics (the call answers `internal_error` with `recovered_path`; the server carries on),
  on SIGTERM / SIGINT / SIGHUP (Ctrl-C, Ctrl-Break, console close on Windows; then exit 143), and
  when the client hangs up with unsaved changes. After an eviction every document call answers
  `evicted` naming the file to reopen; a new process finds recovered files in the write root and
  names them on its first call and in `server_status`.
- **Oversized results are trimmed.** `read_range` returns at most `--max-read-cells` (10 000) cells
  (`max_cells` per call) with `truncated: true`, `next_range` and a `next_step` (item 26: `then_range` after a row cut);
  any result over `--max-result-kb` (256) is cut at its largest list with `truncated`,
  `continue_from` (an `offset`); `list_commands` / `list_functions` take `offset` / `limit`.
- **server_status**: version, memory (RSS on Linux, an estimate elsewhere), open document (title,
  path, unsaved changes, sheets, cells), busy call, jobs, roots, author, limits, eviction, recovered
  files.
- **Forgiving inputs.** Tool names in any spelling (`readRange`, `read-range`) plus common aliases
  (`save`, `status`, `pdf`); argument keys case- and spelling-insensitive plus synonyms (`file` →
  `path`, `address` → `cell`/`range`, `data` → `values`); scalars coerced (`"true"`, `"12"`, a
  flat list as one row); enum values in any case; command ids in `execute_command` in any case;
  sheet names case-insensitive. What was reinterpreted or ignored comes back in `warnings`.
- **Caller identity.** `--author NAME` and a `caller` argument on every tool: notes/comments carry
  it, and saves write it as `cp:lastModifiedBy` (and `dc:creator` when the workbook has none).
  New `DocProps::last_modified_by` (model, xlsx read/write, `file.properties lastModifiedBy`).
- `structuredContent` on every result; `caller` / `async` on every tool, `overwrite` on the tools
  that write files.
- Contract-test hooks `debug_sleep` / `debug_panic` exist only with `GRIDCRAFT_MCP_TEST_HOOKS=1`.
- Upstream unit tests in `crates/mcp/src/tests.rs` that expected JSON-RPC `-32602` for bad
  arguments now expect an `invalid_argument` tool result (the contract's choice).

## 3. Arabic and complex text: shaping, bidi, embedded subset fonts, RTL sheets

- **`crates/text` (`gridcraft-text`, layer 0, new).** Fonts come from craft-fonts (see "Fonts"
  below). Lines are ordered with the Unicode Bidirectional Algorithm (`unicode-bidi`); the
  paragraph direction is the one given, else the first strong character's (an Arabic cell is
  RTL). Runs are shaped with HarfRust (Arabic joining, ligatures, marks, mirrored brackets);
  characters pick a face by script, neutrals stay with their run, a character the face lacks goes
  to the first face that has it. Glyph outlines come from skrifa.
- **PDF (`crates/pdf`).** New `TextMode`: `Standard` (upstream), `Auto` (standard fonts for
  plain left-to-right WinAnsi text, embedded shaped text for everything else) and `Embedded`
  (every string; the default since round 2, see "PDF fonts by default"). Embedded text is a Type0 /
  CIDFontType2 font per face with a **subset** FontFile2 (`subsetter`, Flate-compressed),
  `CIDToGIDMap`, `/W` widths and a `ToUnicode` map. Every (glyph, text) pair has its own CID, because
  shaped Arabic draws different letters with one glyph plus dots; marks follow their base in the
  content stream; glyphs are placed with one `Tm` per line and `TJ` adjustments, so text
  extraction (pdftotext) reads `البند`, `الإجمالي` in order and copy/paste works.
- **Cells.** `Alignment::reading_order` (model, xlsx `readingOrder` read/write, new command
  `home.textDirection {range, direction: context|ltr|rtl}`, MCP `format_range direction`).
  General-aligned text starts at its reading start (Arabic right-aligned), numbers stay right.
- **RTL sheets** (`view.rightToLeft`, `sheet.right_to_left`): PDF and PNG draw the sheet mirrored
  (column A on the right, row headings on the right, overflow to the left), text and pictures
  not flipped; charts, pictures and shapes are anchored from the right. Rotated text is placed
  exactly (round 2): a run from origin O at angle a, ending at E, is drawn from the reflected E at
  angle −a, so it covers the reflected baseline with its ascent on the reflected side (test
  `rotated_text_on_right_to_left_sheets_is_the_exact_mirror`: at ±30°, 45°, ±90° and 15° the RTL
  ink box equals the reflected LTR ink box within one pixel).
- The sheet painter (`crates/engine/src/cmd/print.rs`) now draws on a `Canvas` trait (PDF page or
  raster canvas) and measures text with the surface's own metrics (shaped widths for wrapping,
  alignment, shrink-to-fit, `####`, chart labels).
- Tests: `gridcraft-text` (bundled faces, joining, visual order, mixed lines, outlines),
  `gridcraft-pdf` (`embedded_fonts_carry_arabic_as_subset_type0_fonts`,
  `embedded_text_is_extractable` with pdftotext), engine `print::tests::arabic_cells_are_right_aligned_…`,
  `right_to_left_sheets_put_column_a_on_the_right`, `pdf_embeds_subset_fonts_for_arabic_only_where_needed`,
  xlsx round trip of `readingOrder`, contract `render::arabic_pdf_export_embeds_subset_fonts`.

## 4. Headless renders and PDF export with page setup

- **`crates/raster` (`gridcraft-raster`, layer 0, new):** a tiny-skia canvas with the PDF page's
  drawing calls (fills, strokes, dashes, polygons, circles, clips, images) and shaped text filled
  from glyph outlines; PNG output. Sizes are capped (16 384 px a side, 100 Mpx).
- **`file.renderPng`** (engine command): `{range?, sheet?, scale?: 0.1–8, gridlines?, headings?,
  maxPixels?, path?}` draws a range (default the print range) with the PDF painter — fills,
  borders, number formats, fonts, merged cells, conditional formats, charts, pictures, shapes,
  sparklines — to PNG (file or base64). Whole columns/rows mean their used part.
- **MCP tools:** `render_range` (a range; inline MCP `image` content when no `path`, ≤ 2 MB),
  `render_sheet` (the whole sheet scaled to `max_pixels`), `export_pdf` (`path`, `sheets`, `range`,
  `paper`, `orientation`, `fit_width`, `fit_to_page`, `repeat_header_rows`, `margins`,
  `gridlines`, `headings`, `header`, `footer`, `fonts`, `pages: "2-5"`), which applies the page
  setup to the sheet(s) and exports with embedded subset fonts. `file.exportPdf` takes `fonts` and
  `pages` (a part of a long export, numbered as in the whole; an out-of-range part says how many
  pages there are).
- Tests: engine `png_renders_refuse_hostile_sizes`, raster unit tests, contract
  `render::arabic_png_render` (Arabic right-aligned in A1, numbers right, inline image block,
  fitted sheet, RTL sheet with A on the right) and `render::pdf_page_setup` (A4 landscape,
  fit to width over several pages, header row repeated on every page, footer page numbers).

## 5. Recalculated formulas

(`file.build` / `build_workbook`, the one-call workbook from a JSON spec, was removed in item 63.3: see the last section.)

- **`formulas.recalculate`** (MCP `recalculate`; CLI `gridcraft-cli recalculate book.xlsx [--out]
  [--json]`): a full recalculation, with the count of formulas and the cells that evaluate to errors.
  `gridcraft-cli check` stays as the oracle (cached values vs recalculation, round-trip fidelity).
- CLI `gridcraft-cli render book.xlsx out.png [--range] [--sheet] [--scale]`.
- Tests: `authoring::recalculate_reports_formulas_and_errors`.

## 6. In-place edits that keep charts, PivotTables, slicers and unmodelled parts

- **Table slicers in XLSX** (`crates/xlsx/src/slicers.rs`, new): upstream modelled slicers but
  neither wrote nor read them (a save dropped them). Now the slicer part, the slicer cache
  (`x15:tableSlicerCache tableId column`), the workbook and sheet extensions, the `Slicer_<column>`
  defined name and the drawing frame (`mc:AlternateContent` `sle:slicer`) are written, and read
  back from Excel files; the selection is the table's filter.
- **PivotTable slicers** (round 2). Model: `Slicer::pivots` lists the connected PivotTables
  (`Sheet2!PivotTable1`, Excel's Report Connections); `column` is the source field. Engine: the
  slicer's selection filters every connected PivotTable when it is computed (`pivot::compute`),
  `insert.slicer {pivot, column}`, `slicer.connections {pivots}`, `slicer.list`, and
  `slicer.toggle` / `slicer.selectAll` accept a slicer by caption; renaming the PivotTable's sheet
  rewrites the links, deleting the PivotTable removes its slicers. XLSX: written as Excel 2010
  does — the `x14` slicer cache naming its PivotTables by `tabId` (the sheet's `sheetId`) and name,
  `data/tabular pivotCacheId` matching the cache's new `x14:pivotCacheDefinition pivotCacheId`,
  the items with their `s` selection flags, the `x14` sheet `slicerList`, the `a14` drawing frame,
  the `Slicer_<field>` name, and the selection as hidden items of that field in every connected
  PivotTable (on an axis or not). Every id is regenerated on each save; a slicer whose
  PivotTables or field are gone is left out, so nothing dangles. PivotTables one slicer connects
  now share one PivotCache (Excel's rule; `pivot.rs` builds a cache over several PivotTables, with
  the union of their axis fields, groupings, calculated fields and the slicer fields). Read back
  from Excel files: the selection comes from the cache items and the PivotCache's shared items;
  the hidden-items filter Excel also wrote for that field is folded into the slicer (it owns it).
  `refreshOnLoad="1"` stays on every cache, so Excel recomputes the report on open; PivotTable
  definitions, caches, records and styles (`pivotTableStyleInfo`) are rewritten from the model.
- Test fixture `tests/mcp-contract/fixtures/pivot-slicer.xlsx` (made by `make_pivot_slicer.py` in
  the same folder, laid out as Excel 2016 saves it: cacheId 5 vs pivotCacheId 2, a slicer on a
  field on no axis with one item selected, a slicer on a row field, custom properties). Tests:
  `gridcraft-xlsx tests::pivot_slicer::*` (read, write with a renamed and moved sheet, every
  reference consistent, nothing dangling when the PivotTable is gone), engine
  `cmd::slicer::tests::*` (the report follows the slicers, sheet rename, save/reopen, delete,
  `insert.slicer {pivot}`), contract `authoring::pivot_and_slicers_survive_open_edit_save_reopen`
  (open → edit source → refresh → rename sheet → insert rows → save → reopen in a new process →
  clear a slicer → save; `tabId`s, `refreshOnLoad`, style and custom properties checked; `check`
  passes).
- Fixed along the way (an upstream calc bug the command fuzzer hit once the command list grew): a
  dynamic array that reads its own old spill range now gets the same values from an incremental
  recalculation as from a full one — stale spilled values of a formula being recalculated are
  never read back (`calc/src/recalc.rs`; test `self_referencing_spill_agrees_with_full_recalc`).
- **MCP editing tools**: `insert_rows`, `insert_columns`, `delete_rows`, `delete_columns`
  (`"7"`, `"5:7"`, `"C"`, on any `sheet`), `rename_sheet`, `add_sheet`, `conditional_format`,
  `data_validation`, plus the existing `write_range`, `set_cell`, `format_range`.
- Charts, PivotTables (caches and tables) and the pass-through parts (custom document properties,
  custom XML, external links, controls, OLE objects…) were already kept by upstream's model and
  `passthrough.rs`; the contract test proves it end to end over MCP.
- Test: contract `authoring::in_place_edits_keep_charts_pivots_slicers_and_unmodelled_parts` — a
  customer workbook with a table, chart, slicer, PivotTable, custom document properties and a
  custom XML part is opened, edited (cells, rows, columns, conditional format, validation, a new
  sheet with an Arabic name, a formula across sheets) and saved in place: the original becomes
  `OLD_customer.xlsx`, every part survives (custom parts byte for byte), the edits are there,
  `lastModifiedBy` is the caller and `gridcraft-cli check` passes. Engine
  `build::tests::table_slicers_round_trip_through_xlsx`.

## Fonts (round 2): craft-fonts, as in WordCraft and DeckCraft

- The four Noto files vendored in round 1 are gone (`assets/fonts/whiq/` and their ATTRIBUTION
  rows): fonts live in [storytold/craft-fonts](https://github.com/storytold/craft-fonts), as the
  upstream rule says. `crates/text/build.rs` follows craft-fonts' `docs/integration.md` recipe and
  DeckCraft's: with `CRAFT_FONTS_DIR=<checkout>` it embeds every font of `fonts/latin-manifest.txt`
  and `fonts/manifest.txt`; without it exports use the PDF standard fonts (the app builds, tests and
  runs; font-dependent tests skip, see below). `.cargo/config.toml` points `CRAFT_FONTS_DIR` at a
  checkout next to this repository (`../craft-fonts`), like DeckCraft's.
- **Pinned craft-fonts commit: `43913056ce82a3fdad0ef69f6b88d1dc922a8104`** (branch
  `pr/latin-presentation-fonts`, the commit DeckCraft's CI and releases pin): Carlito (Calibri's
  metric-compatible substitute), Caladea (Cambria), Liberation Sans / Serif / Mono (Arial, Times New
  Roman, Courier New), each with **Regular, Bold, Italic and Bold Italic**, Inter, Lato, Source
  Sans 3 / Serif 4, Merriweather, Poppins, Montserrat, Open Sans, Roboto, Nunito Sans, Playfair
  Display; Noto Sans Arabic (variable: instanced at weight 400 and 700, so bold Arabic is the real
  bold design); BIZ UDPGothic, BIZ UDMincho, Shippori Mincho (Japanese) and Noto Sans CJK SC
  (Chinese, a CFF font, embedded as CIDFontType0 / `FontFile3 /OpenType`).
- A cell's font name picks the family: the family itself when embedded (Lato, Roboto…), else its
  open substitute (Calibri, Aptos, Segoe UI → Carlito; Cambria → Caladea; Arial, Helvetica,
  Tahoma, Verdana → Liberation Sans; Times New Roman, Georgia → Liberation Serif; Courier New,
  Consolas → Liberation Mono), else Carlito. **Italic and bold italic use the family's italic
  faces** (PDF `ItalicAngle` and the Italic flag set); only a face with no italic design is slanted.
- **`CRAFT_FONTS_REQUIRED=1`** (releases): the build fails when the checkout is missing, a manifest
  is malformed, there is no Arabic font, or no Latin family has all four styles (an un-pinned
  checkout without the Latin manifest fails here). Tests that need fonts fail instead of skipping
  when it is set at test time.
- `server_status` reports `fonts: {faces, families, default}`.
- Binary size: the release `gridcraft-cli` grows from ~20 MB to ~80 MB (about 60 MB of fonts, CJK
  included).

**Release recipe:**

```sh
git clone https://github.com/storytold/craft-fonts ../craft-fonts
git -C ../craft-fonts fetch origin pr/latin-presentation-fonts
git -C ../craft-fonts checkout --detach 43913056ce82a3fdad0ef69f6b88d1dc922a8104
CRAFT_FONTS_DIR=$PWD/../craft-fonts CRAFT_FONTS_REQUIRED=1 cargo build --release -p gridcraft-cli
CRAFT_FONTS_DIR=$PWD/../craft-fonts CRAFT_FONTS_REQUIRED=1 cargo test
tests/mcp-contract/smoke.sh target/release/gridcraft-cli
```

(Windows: the same with `set CRAFT_FONTS_DIR=%CD%\..\craft-fonts` and `set CRAFT_FONTS_REQUIRED=1`;
the path must be absolute.)

## Cancel (round 2)

- **`cancel` tool** (answered by the stdio loop, like `server_status`, so it works while a call
  runs): `{job_id?}` stops the call in progress, or the running job named; it answers at once with
  `status: "cancelling"`, and the call or job then ends with error code **`cancelled`** (job state
  `cancelled` in `job_status` and `server_status`). Asking for an ended job answers `not_running`
  with its status; for an unknown one `not_found`. The client's own `notifications/cancelled`
  (MCP) stops the request it names when that is the call in progress.
- **Safe points** (`gridcraft_core::cancel::checkpoint`): every formula a recalculation evaluates,
  every row `range.setValues` writes, every row read from or written to an XLSX file, every 1 024
  PivotTable source records, every cell an export or picture draws, and the debug sleep. A
  checkpoint that sees the request unwinds (`resume_unwind`, no panic message) to the command
  runner, which **puts the workbook back exactly as it was before the command** (the same snapshot
  the panic guard uses) and rebuilds the calculation state; a command that failed while a stop was
  pending (a nested command was stopped) is rolled back and reported cancelled as a whole. Files
  are written only after the workbook is serialized, so a stopped save or export writes nothing.
  The request targets the worker thread only (`request(thread)`), so nothing else is affected.
- Tests: contract `cancel_stops_calls_and_jobs_and_keeps_the_document` (a 20 s call stopped in
  well under 10 s; a 150 000-row write with formulas run as a job, cancelled part-way, leaves the
  workbook exactly as before and still working; `notifications/cancelled`; `not_running`,
  `not_found`), engine `cancelled_commands_roll_back`.

## Checkpoints and memory (round 2)

- **Periodic checkpoint auto-save** (`gridcraft-cli mcp --checkpoint-edits N` (default 20)
  `--checkpoint-secs S` (default 60), 0 turns either off): a background thread writes the open
  document's unsaved work to its recovered file (`<name>.recovered-<stamp>.xlsx` in the write
  root) after N calls that changed the workbook, or once unsaved changes are S seconds old. One
  file per document, rewritten in place (atomically) each time; eviction, signal and hang-up
  auto-saves update the same file instead of adding one; saving the document deletes it (the
  saved file is newer). So a hard kill (`kill -9`, Task Manager's End task, a power cut) loses at
  most N calls or S seconds of work, and the next server announces the file (`recovered_files`).
  Writing never blocks calls (the workbook snapshot is immutable). `server_status` reports
  `checkpoint: {path, pending_edits, writes, every_edits, every_secs}`.
- **Memory** is measured on Linux, Windows (working set) and macOS (resident size) with the
  `memory-stats` crate (`/proc/self/statm` remains the Linux fallback), so `server_status`
  `memory.rss_bytes` and `--max-memory-mb` eviction work on all three (`memory-stats` checked for
  `x86_64-pc-windows-gnu` and `x86_64-apple-darwin`).
- Test: contract `checkpoints_survive_a_hard_kill` (no file after 2 changes, one after 3, the same
  file rewritten after 3 more, SIGKILL, the file holds all six edits and the next server lists it;
  a time-based checkpoint; saving removes it; real `rss_bytes`).

## PDF fonts by default (round 2)

- Every PDF the engine writes (`file.exportPdf`, `file.print`, Save As PDF, MCP `export_pdf`)
  now embeds **every** string — Latin included — in subset fonts by default (`TextMode::Embedded`:
  Carlito for Calibri, Liberation for Arial / Times / Courier… see "Fonts"), so the PDF looks the
  same in every reader and on every machine and no base font is left for the reader to supply.
  `standardFonts: true` (MCP `standard_fonts: true`) keeps the smallest file: PDF base fonts for
  plain Latin text, embedded subsets only for Arabic and other scripts; `fonts: "standard"` is
  upstream's base-fonts-only output. Without craft-fonts the base fonts are used.
- Tests: engine `pdf_embeds_every_string_by_default_and_standard_fonts_on_request` (no
  `/BaseFont /Helvetica` by default, `(hello) Tj` only with `standardFonts`, which is smaller);
  upstream's tests that read drawn text as `(text) Tj` ask for `standardFonts`.

## Parity pass (2026-10-18): one contract surface for the three craft forks

WordCraft, GridCraft and DeckCraft were built independently against the same contract; this pass
read the three MCP servers side by side and gave them one shared surface. **`CONTRACT-PARITY.md`**
(the same file in the three repositories) is the table: every contract item, what each app did
before, and the one shape all three answer with now. Where an earlier section of this file says
otherwise (an error code, a field name, a flag, a default), the parity pass and
`CONTRACT-PARITY.md` are what holds. Domain tools keep their names.

| Change | Ported from | Where | Tested by (`tests/mcp-contract/` unless noted) |
|---|---|---|---|
| Error codes from the shared set of 18 (`contract::code::ALL`): `internal_error` → `internal`, `no_ui` → `unsupported`, `unavailable` → `not_available`, `parse_error` → `invalid_request`, `out_of_range` classified; cancel's `not_running` error became a success answer; an unknown tool is a tool result (`not_found` + `closest`), no longer JSON-RPC `-32602`; the error text block is `[code] reason` / `next_step: …` | WC, DC | `crates/mcp/src/contract.rs`, `whiq.rs`, `runtime.rs`, `server.rs` | every call: `harness::Mcp::call` checks the code is in the shared list; `contract::errors_carry_code_reason_and_next_step`, `crates/mcp/src/tests.rs` |
| Progress on every call and job — `progress` 0..1, `stage`, `steps`, `stages` — from a new `gridcraft_core::progress` (the MCP worker turns it on for itself; elsewhere a no-op): formulas recalculated, rows of cells written, sheets read and written, PDF pages drawn; `job_status` and `server_status.current_call` report it | DC, WC | `crates/core/src/progress.rs` (new), `crates/calc/src/recalc.rs`, `crates/engine/src/cmd/edit.rs`, `crates/engine/src/cmd/print.rs`, `crates/xlsx/src/read.rs`, `crates/xlsx/src/write.rs`, `runtime.rs` | `contract::busy_and_jobs`, `contract::large_open_is_a_job`, `progress::tests` |
| `job_status` in the shared shape (`status`, `result` or `error`, a finished job's pictures as content; `is_error` gone); `list_jobs`; `job_status {}` lists | DC, WC | `runtime.rs` (`job_summary`, `job_status`, `list_jobs`) | `contract::busy_and_jobs` |
| `notifications/cancelled` (clients send it on their own timeouts) no longer stops the call: it carries on as a job, its answer kept for `job_status`; `cancel` answers `{cancelled, status, job_id, tool, next_step}` and takes `queued` | WC | `runtime.rs` (`cancel`, `Job::client_cancelled`) | `contract::cancel_stops_calls_and_jobs_and_keeps_the_document` |
| Progress notifications: a request with `_meta.progressToken` gets `notifications/progress` while it runs | WC | `runtime.rs` (`progress_notification`, `gridcraft-progress` thread) | `contract::a_call_with_a_progress_token_gets_progress_notifications` |
| Flags: `--job-after-ms` (15000; was `--call-timeout-ms` 20000), `--busy-after-ms` (300, now settable), `--open-job-mb` (was `--job-open-mb`), `--idle-evict-secs` (was `--evict-idle-secs`), `--max-result-bytes` (was `--max-result-kb`); the old names are still read | WC, DC | `apps/gridcraft-cli/src/main.rs` | `contract::*` use the new names |
| `evict` tool (for a supervisor); `server_status.evicted` is a list `[{name, reason, recovered_path, original_path}]` | DC | `runtime.rs` (`worker_loop`, `evict`), `whiq.rs` | `contract::evicted_work_is_recovered`, `smoke.sh` |
| Recovered files: `<name>.recovered-<YYYYMMDD-HHMMSS>.xlsx` (no milliseconds; `-2`… if taken); reported as `recovered_files: [{path, reason, original, at}]` on the next answer (once) and in `server_status` (was a warning line and a list of paths); a live checkpoint shows under `server_status.checkpoints.files` (`checkpoint` → `checkpoints {every_edits, every_secs, pending_edits, writes, files}`); the start-up scan skips a crash's `.sctmp` | WC, DC | `runtime.rs` (`autosave`, `announce`, `find_recovered`, `stamp`) | `contract::sigterm_autosaves_and_the_next_start_names_it`, `contract::checkpoints_survive_a_hard_kill` |
| `server_status` in the shared shape: `documents [{name, title, path, dirty, active, sheets, cells}]` (was `document` with `unsaved_changes`), `current_call` (was `busy`), `memory {rss_bytes, committed_bytes, limit_bytes, measured, source}`, `fonts {source, faces, families, default, arabic}`, `protocol`, `pid`, `backend`, `idle_ms`, `calls`, `busy_replies`, `limits` | WC, DC | `whiq.rs` (`status_value`), `runtime.rs` (`status`) | `contract::oversized_results_are_trimmed` |
| OLD_: `OLD_<name>`, then `OLD_2_<name>` (was `OLD_<stem>-2.<ext>`), and the server's own earlier save is kept too (it was replaced silently: the contract says only `overwrite: true` replaces); reported as `previous_files_renamed: [{path, previous}]` + `notice` + a warning (was `saved[].previous_renamed_to`); recovered files are rewritten in place (they are the server's own) | WC, DC | `crates/engine/src/io.rs` (`save_policy`), `whiq.rs` (`run_tool`), `runtime.rs` | `contract::old_rename`, `authoring::in_place_edits_keep_charts_pivots_slicers_and_unmodelled_parts`, engine `io::tests::keep_old_policy_renames_the_previous_file` |
| Trimmed results continue with `continue_from` on any tool (`contract::trim_from`; on `list_commands` / `list_functions` it is read as `offset`); `max_bytes` per call | WC | `contract.rs`, `whiq.rs` | `contract::byte_budget_trims_any_result`, `contract::tests` |
| `roundtrip_check`: open + save a workbook in memory and report what a save would drop — parts, relationships, content types, binary parts, each XML part's element inventory — with WordCraft's report keys | WC | `crates/mcp/src/roundtrip.rs` (new), `whiq.rs` | `contract::roundtrip_check_reports_what_a_save_would_keep`, `roundtrip::tests`, `smoke.sh` |
| Annotations: `cancel` and `evict` not destructive, idempotent (`cancel` was destructive); `list_jobs`, `roundtrip_check` read-only | — | `whiq.rs` | `contract::annotations` |
| `whiq-release.yml` and `engines.lock.example` (below) | — | `.github/workflows/whiq-release.yml`, `engines.lock.example` | the workflow runs the contract suite and `smoke.sh` on the built binary |

### Fonts: one craft-fonts pin for the three forks

The WHIQ release, the recipe above ("Fonts (round 2)") and `whiq-release.yml` pin craft-fonts
**`43913056ce82a3fdad0ef69f6b88d1dc922a8104`**, the same commit WordCraft and DeckCraft pin now.
The upstream `release.yml` (which says abb8331, for upstream's own signed releases) is not
modified.

### Release workflow

`.github/workflows/whiq-release.yml` (new; the upstream `release.yml` is untouched): on a tag
`whiq-v*` (or Run workflow, with an optional tag to publish) it builds only `gridcraft-cli`, for
`x86_64-unknown-linux-musl` (static: the host's glibc does not matter) on ubuntu-22.04 and
`x86_64-pc-windows-msvc` (static C runtime) on windows-2022, with craft-fonts checked out at the
pin and `CRAFT_FONTS_REQUIRED=1`; runs the contract suite against the built binary on both (`GRIDCRAFT_CLI`), and
`smoke.sh` plus a "statically linked" check on Linux; and publishes a GitHub release with
`gridcraft-cli-<tag>-linux-x86_64.tar.gz`, `gridcraft-cli-<tag>-windows-x86_64.zip` (binary, licences,
the embedded fonts' licences, `CONTRACT-PARITY.md`, `WHIQ-CHANGES.md`, `BUILD.txt`), `SHA256SUMS`
and `engines.lock`. Actions are pinned by commit (checkout, rust-toolchain, rust-cache, as in
upstream CI) or by major (upload/download-artifact); no signing; no secrets (the job's own
`GITHUB_TOKEN` publishes). `engines.lock.example` at the root shows the JSON the platform's build
script reads: a list of `{app, tag, file, sha256}`, one per archive; the release's `engines.lock`
is that file with the real hashes.

Hardened 2026-10-20 (as the P6 clone's workflow, p6-clone de992a2):
- **A published asset is never replaced** (the platform pins each by sha256): `--clobber` is
  gone; a release that already has files makes the publish job fail with a clear error (publish a
  new tag); a release made empty on the Releases page still gets its files.
- **What is built**: a `plan` job resolves the ref. A dispatch naming a tag that already exists
  builds that tag; a new tag builds the dispatched commit, and the release creates the tag there.
  Every checkout uses the resolved ref; the release `--target` and `BUILD.txt` name the checked-out
  commit (`git rev-parse HEAD`), never the dispatched branch head.
- **Reproducible archives**: the Linux `.tar.gz` is `tar --sort=name --mtime=@<commit time>
  --owner=0 --group=0 --numeric-owner | gzip -n`; the Windows `.zip` is written by an inline
  Python `zipfile` script (entries sorted, every date the commit's time in UTC, fixed modes and
  host, deflate level 9) in place of `Compress-Archive`. Checked locally: the same files packed
  twice, with different file times in between, give byte-identical `.zip` and `.tar.gz`.
- **Publish onto a draft** (as WordCraft 228f5e4, after its whiq-v0.7.1 43 MB zip upload reached
  GitHub but its answer did not and gh's retry got 422): the release is created as an empty
  draft, each file is uploaded on its own, after a failed upload the file on the release is
  checked by size and sha256 and kept when it is this file; on a draft only an incomplete file is
  removed and uploaded again (a published release with files still fails the run); the draft is
  published once every file is there, and a draft left by an earlier run is resumed. Checked
  locally against a stub `gh`: a partial file left on a draft is replaced, an upload that
  "failed" after landing is kept, the draft is published; a published release with files fails.


### Test status after the parity pass (Linux x86_64, 2026-10-18, craft-fonts 43913056, `CRAFT_FONTS_REQUIRED=1`)

- `cargo build --release -p gridcraft-cli` succeeds; the contract suite against the release binary
  (`GRIDCRAFT_CLI=target/release/gridcraft-cli cargo test --release -p gridcraft-cli`) passes:
  `mcp_contract` 26/26 (24 before, plus `roundtrip_check` and progress notifications) and the
  CLI's other tests; `smoke.sh` passes on it.
- The crates the pass touched (`gridcraft-core`, `-calc`, `-xlsx`, `-engine`, `-mcp`, `-text`,
  `-pdf`): 720 tests pass, 0 fail, 1 ignored (upstream's); `cargo clippy --no-deps -D warnings`
  and `cargo fmt --check` on `gridcraft-mcp` / `gridcraft-cli` pass.
- musl: `cargo build --release --locked -p gridcraft-cli --target x86_64-unknown-linux-musl` gives a
  `static-pie linked` binary; the contract suite (26/26) and `smoke.sh` pass on it.

## Scatter charts with solid lines (2026-10-20)

The platform's Line-of-Balance chart needs one solid production line per trade. Until now a
`build_workbook` / `insert_chart` scatter wrote every series as markers only (`a:ln` with
`a:noFill`), and a `scatter_lines` series without a colour wrote no `a:ln` at all.

- **Options**, on the chart or on one series (a series' own wins): `line: true|false` (default
  **true** for `scatter` / `xy`: Excel's "Scatter with Straight Lines and Markers"; `false` is the
  old markers-only scatter), `markers: true|false` (default true), `line_width` (points, also
  `lineWidth`; default 2.25, 0.25–20) and `color` (`"#RRGGBB"`; per series as before, on the chart
  it colours every series that has none). `insert_chart` takes the same four (chart-level); the
  MCP tool defaults `line` to true for `type: scatter` (subtype `lines` stays lines without
  markers). The engine's `insert.chart` without these params is unchanged (the desktop app's
  Insert › Scatter is still markers only). Documented in the `build_workbook` and `insert_chart`
  tool schemas and `insert.chart`'s params.
- **Model**: `Series::{line, markers, line_width}` (`Option`, serde default; `None` = what the
  chart kind draws, so every existing chart and file is written exactly as before).
  `engine::cmd::insert::apply_scatter_lines` resolves the options; a styled series without a
  colour gets the renderer's palette colour of its index, so the file and the rendered PNG agree.
- **XLSX** (`crates/xlsx/src/chart.rs`): a styled scatter series writes `<c:scatterStyle
  val="lineMarker"/>`, `<c:spPr><a:ln w=… cap="rnd"><a:solidFill>…</a:solidFill><a:round/></a:ln></c:spPr>`
  (or `a:noFill` when `line: false`), and `<c:marker><c:symbol val="none"/></c:marker>` (markers
  off) or a circle marker in the series colour. Reading keeps width, markers and line where they
  differ from the group's kind. Excel and LibreOffice both draw the line from `a:ln`. Other chart
  types are untouched.
- **Render** (`crates/chart`): the scatter renderer and legend swatches follow a series' `line`,
  `markers` and `line_width`.
- Tests: xlsx `scatter_lines::*` (solid `a:ln` per series, widths, `symbol none`, palette
  fallback, read-back; unstyled and markers-only scatters keep their XML), engine
  `build::tests::scatter_charts_draw_lines_unless_told_otherwise` (defaults, chart- and
  series-level options, `line: false`, other kinds untouched, saved XML, read-back, a bad
  `line_width` names the argument), contract `authoring::scatter_charts_are_solid_lines_per_series`
  (build_workbook and insert_chart over MCP stdio), and the chart crate's fuzz test with random
  `line` / `markers` / `line_width`. `platform_chart_specs_are_understood` now expects the
  platform's `kind: scatter` to come out as `ScatterLines`. Reading a `lineMarker` series with a
  solid `a:ln` and `c:symbol none` keeps `markers: false`, so GridCraft's own render of a saved
  file draws no markers either.
- Also: `tests/mcp-contract/harness.rs` `plain_path` collapsed to a let-chain (clippy
  `collapsible_if` failed `-D warnings` on the previous commit) and `tests/mcp-contract/render.rs`
  `cargo fmt`-ed.
- Status (Linux x86_64, 2026-10-20, craft-fonts 43913056, `CRAFT_FONTS_REQUIRED=1`): every default
  member's tests pass, 1 691 passed, 0 failed, 1 ignored (run one package / test target at a time
  on a small disk), `cargo clippy --workspace --all-targets -D warnings`, `cargo fmt --check`,
  `cargo xtask layers / assets / wasm`, and `tests/mcp-contract/smoke.sh` on the release binary
  (35/35). Proof: `build_workbook` over MCP stdio with a two-series scatter writes one solid
  round-capped `a:ln` per series (`w="28575"` and `w="38100"`, `symbol none` on the second);
  LibreOffice 24 (PDF export) and `gridcraft-cli render` both draw the two lines.

## Formatted workbooks in one call, literal text, document handles (2026-10-20)

What the platform worked around (`shared/chat-engine/server/engines/officeRender.ts`:
`postFormat`, the `'` prefix, `dateFormats`, `serial()` per chat; `scheduleWorkbook.ts`: Gantt and
Timeline bars as codes painted by conditional formats in ink the colour of the fill), now in the
engine. Without the new arguments everything behaves as before.

- (The cell looks, `row_heights`, `freeze`, cell objects and `literal_strings` of `build_workbook` went with it in item 63.3; the
  engine's own commands do each: `format.range` / `home.bold` … `home.fillColor`, `home.rowHeight`, `view.freezePanes`,
  `range.setValues` with a leading `'` for text.)
- **Document handles** (`crates/mcp/src/backend.rs`, `headless.rs`, `whiq.rs`):
  `open_workbook` and `new_workbook` answer with `document: "doc-<uid>"`; every
  document tool takes `document` (the handle or its number) and acts on that workbook, after which
  the workbook active before comes back, so two exports in one process never touch each other's
  document. `server_status.documents` lists every open workbook with its `document` handle (the
  active one first, with sheets and cells). New tool **`close_workbook {document?, discard?}`**
  (refuses unsaved changes without `discard: true`). An unknown handle is `not_found` with
  `open_documents` and `closest`; with `--connect` (a running app) a handle is `not_available`.
  **Every open workbook's unsaved work is kept**: the document snapshot published after each call
  holds every open workbook (`DocSnapshot::others`), and eviction, SIGTERM / SIGINT / SIGHUP, the
  client hanging up and a call that panics auto-save each dirty workbook to its own
  `<name>.recovered-<stamp>.xlsx` (the `evicted` error and `evict` answer list them all in
  `recovered_paths`; `recovered_path` stays the active one's). Periodic checkpoints are per
  document too (`server_status.checkpoints.files[]` with `document` and `handle`), and a workbook
  first seen with unsaved work (just built) is checkpointed without waiting for another edit.
  Test: contract `every_dirty_workbook_is_recovered` (two dirty workbooks → two recovered files on
  SIGTERM, on stdin EOF, on `evict`, and after `kill -9` from their checkpoints; a saved one is
  not copied).
- **`--automation-no-old-copies`** (the name WordCraft and DeckCraft take): saves and exports
  replace files in place, no `OLD_` copies (the supervisor keeps backups);
  `server_status.limits.old_copies` says which (true by default).
- **`_meta["whiq/files"]`** on the tools that read a file or open the document, as in the other
  forks: `open_workbook` `{read: ["path"], opens: true}`, `new_workbook` / `build_workbook`
  `{read: [], opens: true}`, `roundtrip_check` `{read: ["path"], opens: false}`.
- Errors: already one shape everywhere (`isError` with `structuredContent.error {code, reason,
  next_step, …}`, `retry_after_ms` on `busy` / `locked`, the same object as JSON-RPC `error.data`);
  now asserted for a `tools/call` without a name and for unknown handles too.
- Tests: engine `build::tests::styles_row_heights_and_freeze_in_one_call` (looks by range and
  per cell, Gantt fills, borders by side and preset, heights in points, freeze, the saved XML and
  read-back), `build::tests::literal_strings_and_iso_dates` (text kept, dates and date-times,
  leap day, invalid dates stay text, `iso_dates: false`, typed input unchanged, errors naming the
  argument); contract `authoring::build_workbook_formats_in_one_call` (one MCP call, styles.xml,
  `ht`, pane, text and date cells, `check`), `contract::document_handles_keep_two_exports_apart`,
  `contract::old_copies_can_be_turned_off_for_a_supervisor`, and `contract::annotations` /
  `errors_carry_code_reason_and_next_step` extended (`_meta`, `document` on document tools,
  protocol errors).

## File-size pass (2026-10-21): large workbooks stream, take half the memory, and a save is never lost

The owner's rule: no tool is limited by file size. A workbook is read from its file and written
into it as a stream; what has to sit in memory (the cells) takes about 105 bytes a cell instead of
about 235; every in-memory limit is a share of the `--max-memory-mb` budget the platform passes;
and a limit that is reached is said with its numbers. Measured over MCP stdio with the audit's
driver (RSS of the process; BOQ-like sheets with shared strings and a formula column):

| Case | Before (whiq-v0.7.2) | After |
|---|---|---|
| 100k rows × 12 (1.2 M cells, 8.6 MB): open / recalculate / save | 311 / 484 / 358 MB (resident 291) | 183 / 254 / 144 MB (resident 125–137) |
| 500k rows + 10 × 20k (8.4 M cells, 59 MB), no limit: open | 2,129 MB peak, 1,978 MB resident | 994 MB peak, 908 MB resident |
| … save `.xlsx` | 2,343 MB | 982 MB |
| … `roundtrip_check` | 4,279 MB | 2,157 MB |
| … the whole BOQ sheet to CSV (`export_range`) | — (no such tool; read_range 120 calls) | one call, 55 MB file, 911 MB |
| … `--max-memory-mb 400` | opens at 2.1 GB, then every call answers `evicted` | the open stops at row 409,600 with `too_large`: "GridCraft used 404 MB, over the 400 MB this engine process may use (--max-memory-mb …)"; nothing lost |
| … `--max-memory-mb 1024`: recalculate goes past the limit | the next `save_workbook` answers `evicted`; the save never happens | the recalculate answer carries `closed_after_this_call`; `save_workbook` writes the work (66 MB, from the recovered copy, byte for byte) |

| Change | Where | Tested by |
|---|---|---|
| **The package is read from its file**, never whole: a cloneable source (`PosFile`, positional reads) under the zip; `read_xlsx_file`, `sniff_file`, `engine::io::open_xlsx_file` (file.open, roundtrip_check). **Each worksheet streams from the zip into the cell store** (`Package::part_reader`, `xml::parse_streaming_reader`): its XML is never held whole (UTF-16 parts are still converted whole). | `crates/xlsx/src/package.rs`, `xml.rs`, `sheet_read.rs`, `read.rs`, `lib.rs`; `crates/engine/src/io.rs`, `cmd/file.rs` | `xlsx` `whiq_stream_tests::a_workbook_written_into_a_file_and_read_from_it_is_the_in_memory_one` |
| **A save streams into the file**: worksheets are written row by row (flushed every 4 MB) into a staging zip, compressed as they come, and copied raw into the package, which is written straight into the temporary file (`write_xlsx_into`, `io::save_to_path`, `io::write_file_with`: the same root check, atomic rename and `OLD_` policy). The row walk merges the cell store with the few cells kept elsewhere instead of first listing every cell (40 bytes a cell). The bytes are the same as the in-memory writer's. CSV / TSV stream a row at a time (no 512 MB cap, no sparse-sheet refusal) and are written RAGGED: trailing empty cells of a row are dropped (the first row alone is padded to the width of the range, so pandas sees every later row fit; a blank row is one empty quoted field `""`, which readers do not skip), so two cells at the grid's corners (17 GB of commas padded) are a 2 MB file that re-imports to the same two cells (upstream #528 capped the export at 512 MiB and refused; the fork fixes the cause instead). The one refusal is the disk: when the file cannot fit in the folder's free space, stated with both sizes, nothing written (`io::check_disk_for_csv`); a disk that fills part way is reported with the temporary file removed. Auto-saves and checkpoints stream too. | `xlsx/src/write.rs`, `sheet_write.rs`, `package.rs` (`ZipOut::into_writer`, `Staging`), `csv.rs`; `engine/src/io.rs`; `mcp/src/runtime.rs` | the same test (byte-for-byte); `a_range_streams_out_as_csv`, `csv_export_budget`, `whiq_a_two_corner_sheet_exports_small_and_reads_back` |
| **Half the memory a cell**: a row keeps its cells in one vector sorted by column (48 bytes a cell) instead of a B-tree per row (about 135 with the nodes), serialised as the same `{col: cell}` map; a cell read by one formula keeps its dependent inline in the dependency graph (about 40 bytes a precedent instead of 175); a formula read from a file keeps its text, not its parse (about 300 bytes; `Formula` equality is by text, its canonical print), and a recalculation parses each formula when it evaluates it instead of holding every parse for the whole pass. | `crates/model/src/store.rs`, `cell.rs`; `crates/calc/src/recalc.rs` (`Deps`, `PassExprs`) | `store::tests::rows_keep_their_json_shape_and_order`, `recalc::whiq_deps_tests`; every engine, calc and xlsx test |
| **Memory pressure never costs a save.** The memory check runs when a call is over (never during it) and its outcome is part of that call's answer (`closed_after_this_call: {reason, recovered_path, recovered_paths, original_path, next_step}`). A `save_workbook` (or `execute_command` `file.save` / `file.saveAs`) of a workbook the server closed writes its auto-saved copy (or its unchanged original) where it was asked, byte for byte, without opening it (`saved_from`, `evicted`, `next_step`). | `crates/mcp/src/runtime.rs` (`memory_after_call`, `annotate`), `whiq.rs` (`save_evicted`) | `contract.rs` `a_save_after_a_memory_eviction_writes_the_auto_saved_work` |
| **A read stops at the budget with an answer**: reading a sheet checks the process's resident memory every 16,384 rows against `--max-memory-mb` and stops with `too_large` naming the sheet, the row and both numbers, and how to get more room (the engine memory limit, `WHIQ_ENGINE_PROC_MB`), rather than growing until the process is closed. | `crates/core/src/memory.rs`, `sheet_read.rs`, `apps/gridcraft-cli/src/main.rs`, `whiq.rs` (`classify`) | `memory::tests` |
| **Sheets are lazy and leave memory under pressure** (F2: a workbook larger than its memory share no longer stops with `too_large` for size alone). When a package's worksheets, inflated, are more than a quarter of the memory budget, each plain worksheet of 256 KiB or more (values only: no formula, no cell picture) is read for everything but its cells (rows, columns, merges, tables… as ever; the `<c>` elements are scanned, not built) and its cells are parsed from the file the first time one is looked at (`CellStore::from_cold`, `xlsx/src/lazy.rs`; same values and styles as a whole read; the shared strings are not held either: a sheet takes the few it uses from the part). Sheets that have formulas are read whole, and are written to disk as they are read once the cells in memory pass half the budget. A summary of the workbook (`document.inspect`) says each sheet's used range and cell count from the scan, reading nothing. Between commands (`engine/src/pressure.rs`), when the open workbook's cells pass half the budget, the sheets not in use (largest first, never the active one) are written to a spill file (JSON lines, `model/src/spill.rs`; dropped with no write when the file they came from can give them back) and replaced in the saved copy, the undo and redo steps and the clipboard too, so the memory really goes; the next look at a cell reads them back, edits included. A save writes sheet by sheet: a sheet not in memory is read for the save alone and dropped; the compressed sheets wait in a temporary file past a share of the budget, not in memory; a workbook past that size writes its text in the cells (`inlineStr`) instead of building the shared strings table. The one refusal is a sheet that alone needs more than the budget (`cells x 105 bytes`): the command is refused with the numbers (`too_large`) and nothing changes; saving it, closing it and moving between sheets still work. A cold sheet whose source cannot be read again (the file changed, the spill was lost) is said, and a save refuses rather than write it empty. A workbook opened this way keeps the values its file carries until an edit reaches them (no full calculation at open: the dependency graph is built from the formulas, each sheet going back to disk as it is added). Measured on a 2.4 M-cell workbook (8 sheets, 15 MB file), open + one edit + save: peak resident memory 510 MB before, 100 MB after (11 MB after the open). | `model/src/store.rs`, `spill.rs`, `xlsx/src/lazy.rs`, `read.rs`, `sheet_read.rs`, `sheet_write.rs`, `package.rs` (`Spool`), `calc/src/recalc.rs` (`load_graph`), `engine/src/pressure.rs`, `lib.rs` | `xlsx/tests/lazy_sheets.rs`, `engine/tests/lazy_sheets.rs` (a workbook five times the budget opens, edits one sheet, saves; a sheet over the budget is refused and still saved), `store::tests::whiq_*` |
| **Limits follow the machine**: `MAX_PART` / `MAX_TOTAL` / `MAX_ENTRIES` (zip), `build_workbook`'s 5 M cells, the Analysis ToolPak's 1 M input / 4 M output cells and the 16 M-cell array limit are floors; the working limits are shares of the memory budget (half / twice / one entry per KB; one cell per 64 / 32 / 100 / 32 bytes), each refusal giving the numbers and the way in parts. Files read whole (CSV, ODS, XLS, XLSB) may be the size of the budget (was a fixed 2 GB) and the refusal says to save as .xlsx. | `xlsx/src/package.rs`, `engine/src/cmd/build.rs`, `cmd/analysis.rs`, `calc/src/eval.rs`, `engine/src/io.rs` | the budget tests |
| **`export_range`** (new tool): a range (default the used range) written as a CSV file in one call, any size; answers with `path`, `rows`, `columns`, `bytes`. `file.exportCsv` takes `range`. | `mcp/src/whiq.rs`, `engine/src/cmd/file.rs`, `engine/src/io.rs` (`export_csv_range`) | `contract.rs` `export_range_writes_a_whole_range_as_csv` |
| **`roundtrip_check` compares binary parts by their zip CRC-32 and size** and saves into a scratch file (neither package in memory). | `mcp/src/roundtrip.rs`, `whiq.rs` | `roundtrip.rs` tests |

## Preview, reading and batches through the engine (2026-10-30, `whiq-v0.7.4`)

The owner's decision (third ledger item 13): the platform's Preview tab is drawn by the engines,
not by bespoke platform code, and each engine is a complete MCP. GridCraft takes over the
platform's Excel preview renderer (`shared/render/xlsx.ts`, `xlsxChart.ts`, `xlsxFormula.ts`:
exceljs, a hand-rolled formula evaluator for chart data, a 2,000-row / 60-column cap) and draws it
from its own model, with no cap. The agent reads, searches and edits in bulk through the same
server.

- **`render_preview`** (new tool) / **`file.previewHtml`** (new command; `crates/engine/src/preview.rs`,
  `cmd/preview.rs`): one self-contained HTML page with the structure the pane shows today (`.head`
  file name, `.bar` of `.tab` / `.tab.on`, one `.sheet` per tab with `id="s<i>"`, `show(i)`,
  `.chart`, `.cap`), the cells as the sheet shows them: values with their number formats (and
  format colours), fills, fonts, borders (both cells of an edge carry the line, so a gridline never
  wins over a drawn border), alignment (General as the painter decides it, right-to-left text and
  sheets), wrap, indent, merged cells (`rowspan` / `colspan`, cut to the window), column widths and
  row heights (`<col>` / `<tr>` in pixels), hidden rows and columns left out, frozen panes as sticky
  rows and columns (drawn first when the window is scrolled past them), row numbers and column
  letters (sticky), conditional formats (fills, colour scales, data bars, icons), table styles,
  notes / comments (`title`, a red corner), safe hyperlinks (http, https, mailto), sparklines, and
  charts, pictures and shapes where they sit on the sheet. Charts are inline SVG from the same
  primitives the PNG and PDF painters draw (`gridcraft_chart::to_svg`, `crates/chart/src/svg.rs`),
  so every chart kind is drawn, formulas behind them computed by the engine. Each formula cell
  carries its formula (`data-f="=SUM(B2:B9)"`) and every cell with content its address (`data-c`);
  each row its number (`data-r`). Nothing is fetched.
  **Windows, no cap**: `{sheet?, row_start?, row_count?, col_start?, col_count?}` (1-based; column
  by number or letters); without one, the first screenful (100 rows × 30 columns, reaching the
  charts) of the first visible sheet, and in a page the first screenful of the other sheets too
  (60,000 cells together; a sheet still on disk and over 16 MB is not read for it: its tab says it
  is drawn when asked for). The answer: `html`, `window {sheet, sheet_index, row_start, row_count,
  col_start, col_count, range, rows, columns, more_rows, more_columns, next_rows?, next_columns?,
  frozen?, truncated}`, `sheets [{index, name, visibility, used_range, rows, columns, first_row,
  first_column, cells, frozen, charts, images, right_to_left, in_memory}]`, `cells`, `bytes`. A
  window over `max_cells` (default 100,000, at most 2,000,000) comes back in part with the next one.
  `format: page | sheet | rows` (a whole page, the sheet's div to swap in, or the body rows to
  append). The page's script posts `{source: "gridcraft-preview", type: "sheet" | "more", sheet,
  row_start, row_end, rows…}` to its parent when a tab is shown and when the sheet is scrolled near
  the end of its window, for the pane to ask for the next one. `path` previews a file without
  touching the agent's workbook: the open workbook with that file (unsaved edits included), else
  the file opened once and kept open for the next windows (`document`, `opened`), the active
  workbook the same after the call. `html_path` writes the page into a file. The HTML is
  `structuredContent.html` and the second content block, never cut by `--max-result-bytes`.
  CLI: `gridcraft-cli preview <file> <out.html> [--sheet S] [--rows START:COUNT] [--cols
  START:COUNT] [--format page|sheet|rows]`.
- **`export_markdown`** (new tool) / **`sheet.markdown`** (new command): sheets as Markdown tables
  (the row number first, column letters as the header, values as displayed, `|` escaped, line
  breaks as `<br>`, empty rows left out unless `keep_empty_rows`), any size: a page is
  `row_count` rows (the caller's page size) and at most `max_bytes` (default
  `--max-result-bytes`); `next {sheet, row_start, continue_sheets?}` says where to go on. Without
  `sheet` every visible sheet in order under `## Name (A1:F200)`, so one call reads a small
  workbook whole. `formulas: true` gives formula text. `sheets` lists every sheet's used range,
  rows and columns. `path` / `document` as for `render_preview`. The text is
  `structuredContent.markdown` and the second content block. CLI: `gridcraft-cli markdown <file>`.
- **`batch`** (new tool): a list of operations in one call, in order, as ONE undo step:
  `{tool, args}` (or the tool's arguments beside `tool`), `{command, params}` (any engine command)
  or a short `op` (write, set, format, merge / unmerge {range, center?}, chart, conditional_format,
  validation, table, sort, filter, insert_rows…). Transactional by default: when an operation fails
  the workbook (cells, selection, undo and redo) is put back as it was before the batch and the
  error says `failed_at`, `rolled_back: true` and every `results` entry so far; `keepGoing: true`
  runs the rest and keeps what worked (`failed`, each result `ok`); `transactional: false` stops at
  the failure and keeps what ran (WordCraft's batch). A `cancel` between operations undoes the
  batch (`stopped_at`). Tools that open, close or watch documents are refused inside a batch
  (`unsupported`). `commands` is accepted for `ops` and `keep_going` for `keepGoing` (the other
  forks' names). Engine: `Session::mark` / `rollback_to` / `squash_since`
  (`crates/engine/src/lib.rs`); backend: `begin_batch` / `end_batch` (`backend.rs`, `headless.rs`).
  `write_range` already writes any 2-D block in one call (100,000 cells measured; the request
  line may be 16 MB) and `format_range` takes a comma list of ranges.
- **Working a workbook fully** (new tools, each a thin call of an existing command):
  `find {what, sheet?, look_in: values|formulas, match_case?, whole_cell?}` → every match `{sheet,
  cell, value}` across sheets (hidden ones too; none is an empty list), `find_replace {what, with,
  sheet?, match_case?, whole_cell?}` → `{replaced, cells}`, `list_comments {sheet?}`
  (`review.listComments`, new), `add_comment {cell, text, note?}`, `delete_comment {cell}`,
  `define_name {name, refers_to, scope?, comment?, old_name?}`, `delete_name {name, scope?}`,
  `delete_sheet {sheet}`, `delete_chart {chart?, sheet?}`, `delete_table {table, clear?}`.
  `_meta["whiq/files"]`: `render_preview` and `export_markdown` `{read: ["path"], opens: false}`.

Coverage (each row tested on a real .xlsx built, saved, opened by a fresh server, worked, saved and
opened again; `crates/mcp/src/tests.rs`):

| Capability | Tools | Test |
|---|---|---|
| Read values, formulas, formats (displayed text, style) | `read_range` (`formulas`, `formatted`), `get_cell`, `export_markdown` | `coverage_read_…` |
| Read comments and notes | `list_comments`, `get_cell` | `coverage_read_…` |
| Read charts, tables, names, merges, hidden sheets, validations, conditional formats | `inspect_workbook` (and `render_preview` `sheets`) | `coverage_read_…` |
| A picture of a range / the pane's preview | `render_range` (PNG), `render_preview` (HTML) | `coverage_read_…`, `render_preview_draws_a_window_and_says_how_to_page` |
| Create sheets, rows, columns, cells, formulas | `add_sheet`, `insert_rows`, `insert_columns`, `set_cell`, `write_range` | `coverage_create_…` |
| Create tables, charts, validations, conditional formats, comments, names | `create_table`, `insert_chart`, `data_validation`, `conditional_format`, `add_comment`, `define_name` | `coverage_create_…` |
| Edit all of those in one call | `batch` (tools, ops, commands: `chart.set`, `table.style`, `table.resize`, `review.replyComment`…), `format_range`, `rename_sheet` | `coverage_edit_everything_in_one_batch` |
| Delete cells, rows, columns, sheets, charts, tables, comments, names | `write_range` (null) / `edit.clearContents`, `delete_rows`, `delete_columns`, `delete_sheet`, `delete_chart`, `delete_table`, `delete_comment`, `delete_name` | `coverage_delete_…` |
| Search across sheets, find and replace | `find`, `find_replace` | `coverage_search_across_sheets_and_replace` |
| Bulk: 100,000 cells in one call; a 50-operation mixed batch | `write_range`, `batch` | `one_call_writes_a_hundred_thousand_cells`, `a_fifty_operation_batch_runs_in_one_call_as_one_undo_step`, `a_failing_batch_is_rolled_back_unless_keep_going` |

Tests: engine `preview::tests` (a 300,000-row sheet: first screenful, a window at row 250,001, the
last rows, `max_cells` paging, a 200,000-row window in one call; merges, number formats with
colours, formulas on cells, shared borders, frozen panes; a chart as SVG where it sits; tabs for
every sheet; Markdown paged by rows and bytes), chart `svg::tests`, and the MCP tests above
(`render_preview_and_export_markdown_read_a_file_and_leave_the_active_workbook` too).

Status (Linux x86_64, 2026-10-30, debug build, without craft-fonts): `gridcraft-engine` lib 321
passed, `gridcraft-mcp` lib 39 passed, `gridcraft-chart` `svg` 1 passed, the stdio contract
suite (`cargo test -p gridcraft-cli --test mcp_contract`) 34 passed; `cargo fmt --check`,
`cargo clippy --no-deps -D warnings` on chart / engine / mcp / cli, and `cargo check --target
wasm32-unknown-unknown` on engine and chart clean. (`cargo clippy` without `--no-deps` stops on
upstream's `crates/model/src/spill.rs` `SystemTime::now` with the newer clippy 1.97: not touched
here.) The preview was also looked at in headless Chromium (a 60-row sheet with a frozen header,
data bars, a column and a pie chart on the grid; a merged title and Arabic text).

## A customer's file keeps what an edit did not touch (2026-10-31, `whiq-v0.7.5`)

The platform's edit-in-place check on an openpyxl-made workbook (`selfchecks/shared/craftEditInPlace.selfcheck.ts`)
found what the engine's own `roundtrip_check` reported changing on save. Owner rule: editing a customer's file must
not lose anything it holds. Every one of these is now written back as the file had it while the edit leaves it
alone, and from the model (as before) once the edit changes it:

- **The theme part verbatim** (`crates/xlsx/src/read.rs`, `kept.rs`, `write.rs`): the part's bytes are kept at read
  (workbook-level kept element, slot `theme`) and written back while the model's theme still reads the same from
  them (`read_theme(kept) == wb.theme`): effect styles, gradient fills, the per-script font table (`<a:font
  script="Arab" …>`, which Arabic workbooks rely on), the theme name and everything else. A theme changed in
  GridCraft is written from the model.
- **Charts the edit did not touch, from their own part** (`passthrough.rs` `KeptReader::charts`, `kept.rs`,
  `drawing.rs`, `sheet_write.rs`; model `PreservedChart` in `Preserved::charts`): each chart part is kept with the
  parts behind its relationships (chart style, colours, user shapes, embedded data: `CHART_SHEET_GRAPH`) and a
  fingerprint of the chart as read. While the model's chart is unchanged (cell edits elsewhere included) the save
  writes that part back byte for byte, its `numCache` / `strCache` refilled from the cells (any prefix; a formula
  naming no cell here keeps its cache) — series line styles (`spPr` / `a:ln` / `a:prstDash`), colours, layout,
  namespaces, the category reference kind all stay. An edited chart (type, title, series, references moved by an
  inserted row…) is written from the model.
- **The chart's anchor as it was** (`top_level_fragments`, `Obj::Kept`): the drawing's anchor element holding the
  chart is kept (namespace declarations, the default one too, added) and written back while the chart has not
  moved or been resized — a `oneCellAnchor` with its extent stays one — with the chart's new relationship id and a
  drawing-object id unique in the drawing. A moved chart gets GridCraft's `twoCellAnchor` from the model.
- **The indexed colour palette** (`<colors>`: `indexedColors`, `mruColors`) is written back in `styles.xml` after
  `tableStyles`, as read.
- **`workbookProtection` as it was** (an empty `<workbookProtection/>` too), while the structure protection and its
  password hash are the ones read from it; changed in GridCraft, it is written from the model.
- **`docProps/core.xml` dates**: `dcterms:created` kept (`DocProps::created`), `dcterms:modified` set to the save
  time by every `.xlsx` save of the engine (`io::save_to_path`, `w3cdtf_now`; a workbook with no creation date gets
  the save time for both). The writer itself stays deterministic (it writes what the model holds), so two writes
  of one model are the same bytes.

`roundtrip_check` on the platform's `cost-report.xlsx` (openpyxl) before → after: theme (24 element kinds), chart
(`spPr`, `a:ln`, `a:prstDash`, the category `numRef`), drawing (`oneCellAnchor`, `ext`), `colors` (64
`rgbColor`), `workbookProtection` and core `created` / `modified` were lost → none. Still reported, by design: the
worksheet parts are rewritten from the model (inline strings become shared strings, identical adjacent column
ranges are written as one, openpyxl's default `sheetPr` is not written, column widths round-trip through pixels:
22 → 22.00390625) and `docProps/app.xml` names GridCraft as the saving application (openpyxl's `AppVersion` goes).

Test: contract `authoring::a_customer_file_edited_in_place_keeps_what_the_edit_did_not_touch` — a workbook laid out
as openpyxl writes one (default namespaces, inline strings, a one-cell chart anchor, series line styles, a stale
value cache, the palette, an empty `workbookProtection`, created/modified dates) is checked with `roundtrip_check`
(none of those parts reported), opened, one cell edited and saved: the theme is byte for byte the original, the
chart part is the original with its cache's edited value refilled and nothing else changed, the anchor is the
one-cell anchor with its extent, 64 palette colours, `<workbookProtection/>`, `created` kept and `modified` the save
time; then a row inserted above the chart's data moves the chart and its anchor, both written from the model with
the new references and row, the theme still verbatim. The fixture's theme is original content (the theme openpyxl
bundles is derived from Office's and is not committed here). Unit: `kept::tests` (caches refilled with a `c:`
prefix and an `&` in the sheet name, a cache of another workbook kept, damaged XML refused; anchor fragments with
the default namespace, relationship id rewritten, object renumbered).

Also: `crates/model/src/spill.rs` read the std clock for a folder-name salt, a method `clippy.toml` disallows
(it traps on wasm; clippy 1.97 stopped `cargo clippy` there): it reads `gridcraft_core::date::unix_now_ms` now, and
the native test `spill_claim` allows the lint where it sets a file's age.

Status (Linux x86_64, 2026-10-31, debug, without craft-fonts): contract suite 35 passed (the new test included),
`gridcraft-xlsx` 184 + `lazy_sheets` 1, `gridcraft-engine` lib 321 and its 15 integration tests (the command
sequence fuzzer's XLSX round trips included), `gridcraft-mcp` 39, `gridcraft-model` 19; `cargo fmt --check`,
`cargo clippy --no-deps -D warnings` on model / xlsx / engine / mcp / cli, `cargo check --target
wasm32-unknown-unknown` on model / xlsx / engine.

## VBA, protection, formulas and charts: the v0.7.5 test investigation (2026-10-31, `whiq-v0.7.6`)

A test investigation of v0.7.5 found twelve defects, and the platform's corpus run two more (G1, G2). Each fix has a test that failed on v0.7.5
(`crates/mcp/src/tests_v076.rs`: 15 tests through the MCP tools, plus the unit and contract tests named below).
The test files are built with XlsxWriter by `tests/mcp-contract/fixtures/make_vba_protection.py`
(`vba-button.xlsm`, `protected-perms.xlsx`; XlsxWriter's Office-derived theme part is taken out, the
VBA project is a placeholder blob). No customer file is used.

### VBA and protection

1. **VBA code names are kept** (HIGH). `<workbookPr codeName>` and `<sheetPr codeName>` are read into
   `Workbook::code_name` / `Sheet::code_name` (model, JSON `code_name`; `read.rs`, `sheet_read.rs`) and
   written back (`write.rs`, `kept::sheet_pr_xml`). A rename keeps the code name (VBA modules bind by
   it); a copied sheet, and a sheet inserted in a workbook whose sheets have code names, gets a fresh
   `SheetN` (`sheet.rs` `fresh_code_name`), so no two sheets share one. The workbookPr / sheetPr
   attributes the model does not hold are kept as read (CT_WorkbookPr: `defaultThemeVersion`,
   `filterPrivacy`, `backupFile`, `updateLinks`…; CT_SheetPr: `published`, `syncHorizontal`,
   `transitionEvaluation`…, `filterMode` only while the sheet has a filter), with `<outlinePr>` and
   `pageSetUpPr autoPageBreaks` (pass-through slots `workbookPr`, `sheetPr`, `outlinePr`,
   `pageSetUpPr`; only schema attributes, escaped). `inspect_workbook` shows `codeName` and `macros`.
   Tests: `vba_code_names_and_the_other_workbook_and_sheet_properties_survive_a_save` (open the .xlsm,
   edit, save, save again: `codeName="ThisWorkbook"` with `defaultThemeVersion`, `Sheet1` with
   `outlinePr summaryBelow="0"`, fit to page and tab colour, `InputSheet`, the VBA project),
   `a_copied_sheet_gets_a_code_name_of_its_own`.
2. **The workbook structure lock holds** (MEDIUM). `sheet.rename`, `sheet.move` (and copy),
   `sheet.hide`, `sheet.unhide` and `sheet.tabColor` refuse under `lockStructure` like insert and
   delete did, and every commit is checked as well (`cmd/mod.rs` `check_structure`): an edit that
   adds, removes, renames, reorders, hides, shows or recolours sheets while the structure stays
   protected is refused, whichever command made it (the Scenario Summary report's new sheet
   included). One message for all of them (`STRUCTURE_LOCKED`). Test:
   `a_structure_lock_refuses_every_sheet_change_excel_refuses` (eight calls, code `protected`, the
   sheets unchanged; after unprotecting the same calls go through).
3. **Old-style VML form controls are kept** (MEDIUM). A sheet whose only drawing is a VML part
   (an XlsxWriter / Excel 95-style button with `FmlaMacro`, check boxes…, no `<controls>`) now keeps
   that drawing when it holds any shape other than a note (`passthrough.rs` `sheet()` /
   `sheet_elements`, `vml_object_types`); it is written back alone or merged with GridCraft's notes,
   and the open warns `form controls (Button) are not shown; they are kept for saving, with the macros
   they run`. Test: `an_old_style_form_button_with_no_controls_part_is_kept_and_named` (the button and
   its macro after a save; with a note added, both in one drawing).
4. **Sheet-protection permissions are kept** (LOW). `SheetProtection` gains `edit_objects`,
   `edit_scenarios`, `insert_hyperlinks`, `pivot_tables` (read in `sheet_read.rs`, written in
   `sheet_write.rs` instead of the hard-coded `objects="1" scenarios="1"`; `review.protectSheet`
   takes `editObjects`, `editScenarios`, `insertHyperlinks`, `pivotTables`). A text box on a protected
   sheet can be edited when objects are. Test: `sheet_protection_permissions_round_trip`.
5. **Protection refusals say so** (LOW). The engine's refusals name the sheet and cell
   (`… is on a protected sheet. (cell A2 on sheet "Locked")`); the MCP server answers them with code
   **`protected`** (`whiq.rs` `protected_error`) and a next step naming the sheet, its unlocked cells
   and its Allow Edit Ranges (`sheet "Locked" is protected: you can still write its unlocked cells
   B2:B4 and its Allow Edit Ranges "Items" (A2:A4). For anything else ask the owner to unprotect the
   sheet`), plus `sheet`, `unlocked_cells`, `edit_ranges`; a structure lock says what it forbids and
   to ask the owner to unprotect the workbook. `inspect_workbook` has `structureProtected` and per
   sheet `protection {password, unlockedCells, unlockedMore, editRanges, allowed}`;
   `export_markdown` opens with a line when the structure is protected and puts one under each
   protected sheet's heading; `render_preview` has `structure_protected`, `sheets[].protected` /
   `protection`, a `.cap.protected` line on a protected sheet and a note in the page head. Test:
   `protection_refusals_say_protected_and_what_can_still_be_edited`.
6. **Saving an .xlsm as .xlsx warns** (LOW/MEDIUM). `file.save` / `save_workbook` to a format
   without macros returns `warnings: ["the workbook's macros (VBA project) were not saved … Save it as
   .xlsm …"]` (the open workbook still holds them). Test:
   `saving_a_macro_workbook_as_xlsx_warns_that_the_macros_are_dropped`.

### Formulas

7. **A name starts with a letter, `_` or `\`** (`lexer.rs`): a word starting with `.` or `?`
   (`=.F35`) is a syntax error at that character; `.5` is still a number. Tests: formula
   `a_word_cannot_start_with_a_dot_or_a_question_mark`, MCP `a_name_cannot_start_with_a_dot`.
8. **The parenthesis auto-close only closes** (`edit.rs` `parse_entry`): only when the formula stops
   early (the error is at its end) are the `)` still open appended, exactly that many; any other error
   is reported with its position, counted in the text as typed (`expected `,` or `)`, found the text
   "no" at character 16`). Parse errors now point at the offending token, not past it (`parser.rs`
   `err_prev`), and name it as typed. Test: `only_missing_parentheses_are_added_and_only_at_the_end`.
9. **Tools say what happened to a formula.** `set_cell` returns `corrected_to` when parentheses were
   added; `write_range` returns `corrected [{cell, corrected_to}]`; a function that is neither built
   in nor a LAMBDA name gives a warning with the closest name (`Sheet1!C1: VLOKUP is not a function
   Excel knows, so the cell shows #NAME?; did you mean VLOOKUP?`, bounded edit distance over the
   registry); a refused write names its cell (`There's a problem with this formula in Sheet1!B8
   (=1+*2): …`) and `build_workbook` its row of the spec and cell (`sheet S, row 2 (cell B3): …`),
   with the warnings of every sheet in its answer. Every syntax and argument-count refusal is
   `invalid_argument`. `evaluate_formula` reads the formula as `set_cell` does (same refusals, same
   correction, `corrected_to`, warnings; `formulas.evaluate {report: true}`). **Dynamic arrays and
   unknown functions:** a function GridCraft does not know is what Excel treats as a user-defined
   function: it is handed its arguments as they are (a UDF's argument may be a Range) and its result
   is the one value shown (`#NAME?`), so nothing in the call is intersected and the call alone does
   not make the formula a dynamic-array one; `=VLOKUP(A1,A1:B2,2,FALSE)` is now saved as a plain
   `<f>` (it was `cm="1" t="array"` because its range argument was taken for a scalar parameter),
   while `=SQRT(A1:A2)` stays `cm="1"` as Excel saves it. The writer learns which names are built in
   from the engine (`gridcraft_xlsx::set_function_oracle`, set by `Session::new`; the file-format
   crate may not depend on the registry). Tests: `formula_writes_say_what_happened`,
   `an_unknown_function_is_saved_as_a_plain_formula`.

### Charts

10. **`inspect_workbook` and `export_markdown` describe charts.** Each chart: `id`, `type` /
    `subtype` (insert_chart's names), `title`, `anchor {cell, dx, dy, width, height, mode}`, `x_title`,
    `y_title`, `y2_title`, and `series [{index, name, kind, values, categories, axis:
    primary|secondary}]` (`series_count` for the old count; `kind` / `at` / `trendlines` stay).
    Markdown lists `Charts on <sheet>:` after the sheet's rows, one line per chart and per series.
    Test: `inspect_and_markdown_describe_each_chart`.
11. **Dual-axis combos on an existing workbook.** `insert_chart` takes `series [{type, secondary,
    name, color}]` (a series of another type or on the secondary axis makes a combo) and `x_title`,
    `y_title`, `y2_title`; the new command **`chart.setSeries {chart, sheet?, series: n, type?,
    secondary?, name?, values?, categories?, color?}`** changes one series of an existing chart
    (`execute_command` or `batch`). `chart.set` takes `sheet` and `y2Title`. Test:
    `insert_chart_makes_a_dual_axis_combo_and_a_series_can_be_moved_to_the_secondary_axis` (both
    ways, saved, both value axes in the parts, reopened: the axis titles and the secondary series).
12. **The secondary axis has a title**: `Chart::y2_title` (model), written on the secondary `valAx`
    and read back from it (`chart.rs`; the primary value axis is now the one the first group plots
    on), `build_workbook` charts `y2_title`, drawn on the right in PNG / PDF / preview when a series
    is on that axis (`render.rs`). Test: the two chart tests above, chart
    `the_secondary_axis_title_is_drawn_when_a_series_is_on_it`.

### From the platform's corpus run (2026-10-31, `docs/engines-corpus/README.md` G1, G2)

G1. **`render_sheet` of a large sheet took minutes and said nothing meanwhile.** The corpus file
    `poi-57181.xlsm` (Apache POI test data; sheet "General", 252 × 264 cells) took 169 s on Windows
    and 24.5 min on a loaded Linux box. Cause: every cell is drawn under its own clip, and the raster
    canvas made each clip a canvas-sized mask, built anew for every clip and copied for every draw
    call (`Mask` cloned in `fill_rect`, `stroke`, `glyphs`…): a 4000 × 1260 picture moved ~5 MB per
    draw, three or four draws per cell. Now (`crates/raster/src/lib.rs`) one mask is kept and moved
    from clip to clip by clearing the old rectangle and setting the new one, it is not copied (the
    pixmap and the mask are borrowed apart), and a draw wholly inside the clip (nearly every cell)
    uses no mask at all; a rectangle fill straddling the clip still is. The same render takes 2.4 s
    on this box (debug build, loaded). And a sheet picture reports progress while it draws
    (`draw_block`: stage `drawing cells`, done of total per pass over the cells, with a `cancel`
    safe point every 512 cells), so `job_status` and progress notifications move during a long
    render (the liveness rule; a PDF keeps reporting its pages). Tests: raster
    `clipped_draws_do_not_cost_the_whole_canvas` (2,000 clipped cells on an 8000 × 3000 canvas: 24 s
    before, under 0.4 s now; the clip still holds), engine
    `a_large_sheet_picture_reports_progress_and_is_quick` (260 × 250 cells), contract
    `a_large_render_reports_its_progress` (progress notifications naming `drawing cells`).
G2. **Excel 2010 form controls keep their DrawingML twin; shared pivot caches stay shared.**
    Excel 2010 writes each form control twice: the legacy VML shape and, in the sheet's drawing part,
    a hidden `xdr:sp` inside `mc:AlternateContent Requires="a14"` whose `a14:compatExt spid` names
    that VML shape. The control (`<controls>`, `ctrlProp`, VML) was kept and the twin dropped (the
    drawing part was not even written when the sheet had no picture or chart). The twins are now
    kept at read (`drawing.rs`, sheet pass-through slot `controlTwin`, without relationship ids) and
    written back exactly, ids included, in the sheet's drawing next to GridCraft's objects while the
    sheet's controls are kept (`sheet_write.rs`, `Obj::Raw`). Pivot caches: every PivotTable got a
    cache of its own on save, so tables sharing one cache in the file (Excel's default for tables on
    one source) came back with copies (`poi-WithChartSheet.xlsx`: 3 caches for 5 tables became 5).
    Tables that read one cache part now carry one `PivotTable::cache_group` (model) and are written
    with one cache again while their source is still the same (`pivot.rs` `add_sheet`, with the
    slicer groups as before); a table whose source was changed gets its own. On the corpus files:
    `poi-mv-calculator-final-2-20-2013.xlsm` 163 twins → 163 (v0.7.5: 0),
    `maa-construction-cost-estimating-template.xlsx` 9 → 9 (v0.7.5: 0, and `drawing1.xml` missing in
    `roundtrip_check`), `poi-WithChartSheet.xlsx` 3 caches → 3 (v0.7.5: 5). Fixtures written by
    `tests/mcp-contract/fixtures/make_controls_pivots.py` (`form-controls-2010.xlsx`: two check boxes
    laid out as Excel 2010 saves them; `pivot-shared-cache.xlsx`: two tables on one cache), both
    failing on the v0.7.5 release binary (0 twins kept; 2 caches). Tests:
    `excel_2010_form_controls_keep_their_drawing_twin`,
    `pivot_tables_that_share_a_cache_keep_sharing_it`.

Also: the command-sequence fuzzer (its picks moved with the new `chart.setSeries` command) found that
Delete Cells / Insert Cells could cut a merged cell and leave two merges overlapping (`C10:G16` and
`D10:E10` after deleting `B10:F15` shifting left). As in Excel ("We can't do that to a merged cell"),
a cell shift whose moving cells hold only part of a merge, or that would cut one at its edge or in
the deleted block, is refused (`check_table_shift`). Test: engine `cell_shifts_never_cut_a_merged_cell`.

| Capability | Tools | Test |
|---|---|---|
| Read a workbook's code names, protection, charts with their series and axes | `inspect_workbook`, `export_markdown`, `render_preview` | `inspect_and_markdown_describe_each_chart`, `protection_refusals_say_…` |
| Create a dual-axis combo; a formula with its correction and warnings | `insert_chart` (`series`, `y2_title`), `build_workbook` (`y2_title`), `set_cell`, `write_range` | `insert_chart_makes_a_dual_axis_combo_…`, `formula_writes_say_what_happened` |
| Edit a chart's series; edit a macro workbook and a protected one in place | `execute_command chart.setSeries`, `set_cell` + `save_workbook` | `insert_chart_makes_…`, `vba_code_names_…`, `an_old_style_form_button_…`, `sheet_protection_permissions_round_trip` |
| Delete / move / hide sheets under a structure lock (refused) | `delete_sheet`, `rename_sheet`, `add_sheet`, `sheet.move` / `hide` / `unhide` / `tabColor` | `a_structure_lock_refuses_every_sheet_change_excel_refuses` |
| Search: check a formula without writing it | `evaluate_formula` | `formula_writes_say_what_happened` |
| Read a large sheet as a picture, with progress | `render_sheet` (`job_status`, progress notifications) | `a_large_render_reports_its_progress` |
| Edit a workbook with Excel 2010 form controls or shared pivot caches in place | `set_cell` + `save_workbook` | `excel_2010_form_controls_keep_…`, `pivot_tables_that_share_a_cache_…` |

Not in scope: untouched sheets byte for byte (the owner's decision).

Status (Linux x86_64, 2026-10-31, debug, without craft-fonts; each test target run alone, the shared disk
being short): contract suite 36 passed (`a_large_render_reports_its_progress` new), `gridcraft-mcp` lib 54
(the 15 `tests_v076` included), `gridcraft-engine` lib 323 and its 15 integration tests (the command
sequence fuzzer included), `gridcraft-xlsx` 185 + `lazy_sheets` 1, `gridcraft-cli` bins 21, `cli` 7,
`text_to_columns_quotes` 1, core 23, numfmt 35, formula 31, functions 123, model 19, calc 60 (1 ignored),
text 6, raster 3, pdf 18, chart 36; `cargo fmt --check` and `cargo clippy --no-deps --all-targets -D
warnings` on model / formula / xlsx / chart / raster / engine / mcp / cli. Not run this round: `ui-egui`
and the desktop app (no space for their builds on the shared disk), `cargo xtask wasm`.
Stdio smoke of the release binary (Linux x86_64, craft-fonts at 43913056, `CRAFT_FONTS_REQUIRED=1`): one
case per fix, 21 checks, all passed; `render_sheet` of poi-57181 "General" in 0.7 s with `drawing cells`
progress notifications.

## Tests

- `cargo test` runs everything; the WHIQ-specific suites:
  - `cargo test -p gridcraft-cli --test mcp_contract` — **the MCP contract suite**
    (`tests/mcp-contract/`, registered as a test of `gridcraft-cli` so it drives that binary over
    stdio). `contract.rs` proves sections 1–8 of the shared contract (error shape, busy, jobs,
    large-open job, oversized results and byte budget, idle and memory eviction with recovery,
    SIGTERM auto-save named by the next process, panic, hang-up, OLD_ rename, confinement with
    symlink escapes, annotations, forgiving inputs, caller identity); `render.rs` the Arabic PNG and
    PDF checks and page setup; `authoring.rs` build_workbook, recalculate, in-place edits and the
    PivotTable + slicer fixture (open → edit → save → reopen → `check`); round 2 adds `cancel`
    and checkpoint tests to `contract.rs`. Set
    `GRIDCRAFT_CLI=target/release/gridcraft-cli` to test a release build. The tests that read PDF
    text use poppler's `pdftotext` when it is installed (and are skipped otherwise).
  - unit tests in `gridcraft-text`, `gridcraft-raster`, `gridcraft-pdf`, `gridcraft-mcp`
    (`contract.rs`, `runtime.rs`, `tests.rs`), engine (`file_access`, `io`, `print`, `build`).
- **Smoke test**: `cargo build --release -p gridcraft-cli && tests/mcp-contract/smoke.sh`
  (or `tests/mcp-contract/smoke.sh path/to/gridcraft-cli`): one JSON-RPC request at a time, the
  way the platform's client talks — initialize, tools/list, server_status, build_workbook (Arabic
  RTL sheet, table, chart, formulas), read_range, render_sheet, export_pdf with page setup, a save
  over an existing file (OLD_), a refused path outside the root, forgiving names, recalculate,
  `cancel`, and the PivotTable + slicer fixture opened, listed and saved — and checks the files,
  that craft-fonts are embedded and memory is measured, every PDF font embedded as a subset
  (Carlito and Noto Sans Arabic, `pdffonts`), the extracted Arabic text (`pdftotext`), both slicer
  caches in the saved file and `gridcraft-cli check` on it. It prints the folder with every output
  and exits non-zero on a failure.
- Run the tests with craft-fonts and `CRAFT_FONTS_REQUIRED=1` (see "Fonts"): font-dependent tests
  then fail rather than skip. Every test executable links the ~60 MB of fonts; on a small disk run
  `cargo test -p <crate>` one crate (or `--test` target) at a time.
- Round 2 status (2026-10-18, craft-fonts at the pinned commit, `CRAFT_FONTS_REQUIRED=1`): every
  default member's tests pass — 1 683 passed, 0 failed, 1 ignored (upstream's) — plus `cargo clippy
  --all-targets -D warnings`, `cargo fmt --check`, `cargo xtask layers / assets / wasm`, the
  contract suite against the release binary (24/24) and the smoke script on the release binary.

## Not done / known limits

- Scripts with no craft-fonts face (Hebrew, Devanagari, Korean Hangul…) have no glyphs in
  exports; Arabic, Latin, Greek and Cyrillic (Carlito, Liberation), Japanese and Chinese do.
  Arabic script has no italic design anywhere, so italic Arabic is slanted; CJK has no bold or
  italic face in craft-fonts, so bold CJK is the regular weight and italic CJK is slanted.
  System fonts are not looked up (every export looks the same on every machine).
- Upstream's docs (`docs/*.md`, ROADMAP) are not edited by the fork; this file is the record.

## v0.7.7 — hosted-test findings (2026-11-01)

- **Structural tools confirm** — `insert_rows`, `delete_rows`, `insert_columns`, `delete_columns` answer
  `{ok, sheet, inserted_rows|deleted_rows|…}` and `rename_sheet` `{ok, renamed: {from, to}}` instead of `null`, so an
  agent need not read back to know what happened and where (`crates/mcp/src/whiq.rs` `confirmed`).
- **A sheetless batch operation names the sheet it used** — an op with no `sheet` and no `Sheet!A1` reference acts on
  the active sheet; its result now carries `sheet`, and a workbook of several sheets adds a warning (a hosted run had
  overwritten another sheet's formula silently). Test: `tests_v076.rs`
  `structural_tools_confirm_and_a_sheetless_batch_op_names_the_active_sheet`.

## add_sheet without a position appends at the end (2026-11-02, whiq-v0.7.8)

The tool says "default: after the last"; the engine's own default is Excel's "+" (after the ACTIVE sheet), so after
`build_workbook` (active sheet 0) an agent's new sheets landed at position 1 and it had to reorder them by hand (pilot).
`add_sheet` with no `before` now passes the end position. Test `add_sheet_without_a_position_appends_at_the_end`
(`crates/mcp/src/tests_v076.rs`).

## A picture keeps its aspect ratio unless unlocked (2026-11-02, whiq-v0.7.9)

Owner's rule, as in Excel and PowerPoint: `insert.picture` (floating) and `object.move` on an image lock the ratio by
default. One side given, the other follows (a width alone used to leave the height at the picture's own, stretching it);
both given, the width wins and the answer's `note` says the height asked for was not used and that `lockAspect: false`
sets both freely, warning that a large change of shape squeezes or stretches the photo. With `lockAspect: false` both
apply as given and the note says the shape changed. Answers carry `width` / `height`. Charts and shapes move and size as
before; the desktop app's drag handle passes `lockAspect: false` and resizes freely as it did.
Test: `tests.rs` `whiq_pictures_keep_their_aspect_ratio_unless_unlocked`.

## Desktop-only tools are not listed headless (2026-11-27)

The platform runs the server headless, where `screenshot` can only answer that it needs the desktop app; an agent offered
it wastes a call on a refusal. `tools/list` now lists it only when the app is attached (`--connect`): hidden, not removed —
a call still answers that it needs the app, and the pictures an agent can have headless stay listed. With the app every tool is
listed as before, annotations unchanged. `crates/mcp/src/whiq.rs` (`DESKTOP_ONLY`, `listed_tools`); `server.rs`; the runtime answers `tools/list` through its local server, whose backend now carries the real one's `has_ui` (`RuntimeConfig::has_ui`, set by the CLI).
Test: `crates/mcp/src/tests.rs` `desktop_only_tools_are_listed_only_with_the_app` (headless every tool but those named, a
hidden call still answers that it needs the app; with an app every tool, the hidden ones' annotations checked) and
`the_stdio_loop_lists_desktop_only_tools_only_with_the_app` (the same through `runtime::serve`).

## Item 26: no limit of ours the caller is not told about (2026-11-28)

The platform's ledger item 26 (the owner's nine rules for the limits inside the engines we own, 2026-11-28). Every number found
in the inventory (`docs/item26-inventory/gridcraft.md` in the platform) is now one of: refused in words, said in the answer,
marked `AGREED LIMIT (owner, 2026-11-28)` with its reason, or removed.

- **Excel's 32,767 characters in a cell** (decision 26.3.1, owner 2026-11-28: "Excel character limit - agreed, refuse and let agent
  know") — `cmd/edit.rs` `text_fits_cell`: a write of longer text into a cell is refused in words and writes nothing (typed input,
  `range.setValues` and so `write_range` / `build_workbook`, a paste, Find and Replace, Text to Columns; before, it was stored whole
  and Excel cut it when it opened the file); a link's text, Flash Fill's values and a table header made unique by its number are
  held to it too. Counted in UTF-16 units, as Excel counts (an emoji is 2). A file that holds a longer cell is read as it is. The
  number is one constant, `gridcraft_functions::MAX_TEXT`, which a formula's text result over it (`#VALUE!`, REPT too) and a text
  box share.
- **One answer rule** (rule 2) — `crates/mcp/src/answer_cap.rs`: an answer over 131,072 characters (sized as sent: escaped
  length) is cut by structure, `result_truncated` says what was kept, and the whole answer is saved in the write root. A picture is
  its own content block, outside the rule; an inline PDF too large for it is refused with the way to get it as a file. Reading
  tools page by size instead: their continuation repeats nothing.
- **Lists in answers** (rule 3) — `answer_cap::listed`: a tool that changes the workbook shows the first 25 items of each list
  in its answer, with `<list>_total` and `<list>_note` naming the file that holds every one. Reading tools return what is asked.
  The lists the engine capped itself without a word are no longer capped there (corrected formulas, warnings, recalculation
  errors: the rule cuts them and says so) or show 25 with their count (unlocked ranges, undo and redo labels).
- **read_range** (fault A8) — an answer larger than the rule is cut to the whole rows that fit, a row larger than it to the
  cells that fit, a cell larger than it to the start of its text (`cell_cut`, which names `export_range` for the whole cell). The
  answer names the part it holds (`range`), `next_range`, and after a row cut `then_range` — the rows after that row, which were
  never named (an agent that followed `next_range` stopped at the end of the row). read_range takes no `continue_from`.
- **Wrong input refused in words** (rule 1) — a parameter of the wrong type, a number out of its range, an unknown style or
  preset, a cell or list past the sheet's edge, a sort key outside the range, an unknown file kind: refused with what was sent and
  what is accepted; text sent for a number is refused ("send it without quotes"), never converted. A command call whose parameter
  is not read is refused (`execute_command`: an unread top-level key, unless the command's help names it), and one that only opened
  a dialog and changed nothing is refused and undone. `delete_sheet` and `delete_chart` need their target.
- **Defaults said** (rule 4) — insert_chart answers where it put the chart and its size; an empty export answers
  `written: false`; a narrowed read, a lazily opened file, a blank workbook, a CSV's encoding, separator and cut, a recalculation
  cut at the nesting limit, a PDF cut at 2,000 pages, a script's skipped steps: each said in the answer.
- **References count their blanks as Excel does** (fault C3) — a reference over 16,384 cells was read only to the sheet's used
  range, so formulas that count or compare blanks answered other than Excel (`COUNTBLANK(A1:A50000)` over 3,000 numbers: 0, not
  47,000; `SUMPRODUCT(--(A:A=""))`, `MATCH(TRUE,A1:A50000="",0)`, `FILTER(…,A1:A50000="")`, `ROW(A:A)`, `=A1:A50000` likewise).
  Every reference is now read at its full size, except an argument whose empty cells cannot change the result — the statistics
  that leave out empty cells, TEXTJOIN that leaves them out, SUMPRODUCT and the criteria functions (their ranges to one extent, and only when no criterion
  matches an empty cell), and lookups of a value that cannot match an empty cell — which is read to the used range, as fast as
  before (`crates/calc/src/eval.rs` `used_read`, `used_ranges`; `gridcraft_functions::criterion_matches_blank`). SUM, COUNT and
  AVERAGE walk the stored cells as before. Measured on the release build: an exact whole-column array costs about 75 ns a cell
  (`SUMPRODUCT(--(A:A=""))` about 80 ms), as it does in Excel; `A:.A` still trims.
- **Faults fixed** — work lost to an eviction is said (`unsaved_work_lost`, `evicted`), never "saved"; open_workbook takes the
  file's `password`; sheet-prefixed ranges honoured; formula chains deeper than 256 calculated bottom-first in both calculation
  modes (an existing stack overflow at 2,000 levels); a request is never sent twice to a running app after it was sent; closing
  unsaved work says so before the close.
- **Timers, memory and necessary limits marked** (rules 5, 6) — every timer, memory budget and format limit carries its
  `AGREED LIMIT` comment, and a timer that is hit is said (`job_status`, eviction, checkpoints). The CLI's flags refuse values
  outside what works (`within()` in `apps/gridcraft-cli/src/main.rs`).
- **Thresholds visible** (rule 7) — the Solver's ±100 bound is said in its answer; Goal Seek that stops short says the
  Maximum Change and Maximum Iterations it ran with; the forecast answers the periods it made.
- **The desktop** (rule 8) — a failed AutoSave shows a message; the desktop's own caps
  are marked.

- **Blind review** (11 findings fixed): whole rows / columns are read within the used range and a part is labelled by the cells
  it holds; read_range reads no `continue_from` (it was applied while the answer said it was ignored); ranges of different
  shapes answer #VALUE! as in Excel (trimmed to one extent they matched); an approximate or binary search is read at full size
  (on unsorted data the trimmed window changed its answer); a command that answers data and would open a dialog is not refused;
  an answer with no list to page, or a first item larger than the rule, is cut by structure and saved whole (it was replaced by
  "too large", or paged at 0 for ever); a page that names its offset continues from it; an empty .csv / .txt opens as a blank
  sheet; the blank-workbook warning is checked on the workbook itself; the text block is compact JSON (pretty, it was twice the
  rule); export_markdown's page leaves 16 KiB for the rest of the answer; durations past what a duration holds are refused, not
  a panic; a sort column, an outline level or an orientation angle outside its range is refused; the remaining numbers marked.
  Still open, for the owner: Excel's 32,767-character cell limit (GridCraft accepts longer text).

Tests: `tests/mcp-contract/contract.rs` `item26_review_findings_answer_as_they_should`, `answer_size_rule_pages_reads_and_saves_the_rest`,
`a_size_cut_read_range_names_the_rows_it_holds_and_skips_none`, `a_cut_row_names_the_rows_after_it_and_a_cut_cell_is_said`,
`item26_arguments_do_what_they_say_or_are_refused`, `a_failed_auto_save_says_the_work_is_lost_and_refuses_the_save`;
`crates/mcp/src/answer_cap.rs` tests; `crates/engine/src/cmd/print.rs` `hostile_settings_never_panic_and_cap_pages`; the
recalculation depth tests, `large_references_count_their_blanks_as_excel_does` and
`large_references_keep_shapes_and_searches_as_read_whole` in `crates/calc`.

### Item 26, from DeckCraft's blind review (2026-11-28)

The same faults looked for here: the warnings and the renamed files a call adds after the answer rule, the fast path's server_status
and every error are now held to the rules too (25 of a long list with its total and the file; the answer within 131,072 characters,
cut by structure and saved whole). Job results come from the same answer path and already were.


### Item 29.3 (2026-11-29)

A cut answer is saved whole in the write root, as written above: an error's and server_status's whole copy went to the system's temp folder, where
neither the platform (it reads a cut answer from the engine's write root only) nor an agent could reach it. Contract test:
`a_cut_answer_is_saved_whole_in_the_write_root`.

A call's heartbeat (the progress note sent when no step is counted) comes first a second after the call began, not at once, as in
WordCraft, where a heartbeat at 0 s went out with a quick call's answer and the MCP client, which reads notes after answers, logged
it as a progress of a call it no longer knew ("Received a progress notification for an unknown token"). Here the ticker had not
been seen to do it (the contract test `a_quick_call_gets_no_progress_with_its_answer` passes with or without the change). A note for a counted step is still sent when the step is done, so one sent just before an answer can still be logged that way;
the platform reads such a note as the engine being alive (its liveness check, craftSupervisor.ts).

## Item 29.8: sixteen tools, every other action a command (2026-11-30)

The owner's tests on the tools (White Hat IQ ledger item 29.8, `docs/ITEM29-OFFICE-CRAFT-TOOLS.md` in the platform): 54 tools became 16
for the agent — `list_commands`, `execute`, `batch`, `new`, `open`, `save`, `close`, `build_workbook`, `inspect`, `read_range`,
`write_range`, `export_markdown`, `render`, `server_status`, `job_status`, `cancel` — and two for the platform, marked
`_meta["whiq/audience"] = "platform"`: `render_preview` (the preview pane) and `evict` (the supervisor frees memory). `screenshot` is
listed with the desktop app only, as before.

- **Names.** `execute_command`, `new_workbook`, `open_workbook`, `close_workbook`, `inspect_workbook` are `execute`, `new`, `open`,
  `close`, `inspect`. `save` is one tool: .xlsx / .xlsm / .json save the workbook (Save As), .pdf writes a PDF with page setup (as
  `export_pdf` did; without `path` and with a PDF setting the PDF comes back in the answer), .csv / .tsv with `range` or `sheet`
  write that range (as `export_range` did). `render` draws a range (`range`) or the sheet (as `render_range` / `render_sheet`).
  Errors, job records and notes name the tools by these names (`agent::public_name`). No old name is kept.
- **Removed, the command does it** (31): set_cell `cell.set`, get_cell `cell.get`, evaluate_formula `formulas.evaluate`, select
  `selection.set`, format_range `format.range` (a command of the MCP, listed by `list_commands`), insert_chart `insert.chart`,
  create_table `insert.table`, sort_range `data.sort`, filter `data.filterBy`, undo / redo `edit.undo` / `edit.redo`, recalculate
  `formulas.recalculate`, list_functions `formulas.functions`, insert_rows / insert_columns / delete_rows / delete_columns
  `home.insertRows` …, rename_sheet `sheet.rename`, add_sheet `home.insertSheet`, delete_sheet `home.deleteSheet`, conditional_format
  `home.conditionalFormat`, data_validation `data.validation`, find `edit.find`, find_replace `edit.replace`, add_comment
  `review.newComment` / `review.newNote`, list_comments `review.listComments`, delete_comment `review.deleteComment`, define_name /
  delete_name `formulas.defineName` / `formulas.deleteName`, delete_chart `chart.delete`, delete_table `table.convertToRange`. What a
  tool did more than its command, the command now does (`agent::route`): format.range checked against its schema and run as one undo
  step; formulas.evaluate takes a formula without its `=`; formulas.functions pages with `offset` / `limit` and reads no workbook;
  insert.chart reads a chart type in any case and draws a scatter with lines; insert.table takes the first row as the header;
  data.sort refuses a key that is not a column or an order that is not asc / desc (`invalid_argument`); data.filterBy takes `range`;
  the row / column commands take a sheet prefix and say what they did; sheet.rename says from and to; home.insertSheet appends at the
  end; home.deleteSheet and chart.delete need what they delete; table.convertToRange finds the table in any case and `clear: true`
  clears its cells; the comment commands take `Sheet!A1`; edit.find and edit.replace search the whole workbook unless `sheet` or
  `within` says, every match at once, a number to find as its text, and a find looks at the values as shown unless `lookIn` says.
- **Lifecycle.** `file.open`, `file.openBytes`, `file.new`, `file.build`, `file.save`, `file.saveAs`, `file.close` are refused by
  `execute` and in a batch, naming the tool that does it (the tools give and check the `document` handle).
- **Batch** takes commands only, in `commands` (`{command, params}`), the name WordCraft and DeckCraft use; `ops`, the `op` shorthand
  and tool calls in a batch are gone (the same actions under other names), and its description says so. Each operation that fails half way leaves nothing of itself, as a call does (`rolled_back`), also with `keepGoing`.
- **The files a command reads**: `execute` and `batch` carry `_meta["whiq/files"].commands` — the commands that read a file the call
  names and the params naming it (`insert.picture`, `data.fromTextCsv`, `data.getData`: `path`), so a supervisor stages those files
  as it stages a tool's `read` arguments. The contract test checks the list and that each is a command.
- **list_commands shows what a route reads**: a command that took over a tool's parameters says them in its summary — `sheet` on
  the row and column commands, chart.delete, edit.find and edit.replace; `clear` on table.convertToRange; `range` on data.filterBy;
  `offset` / `limit` on formulas.functions (`agent::EXTRAS`). Found by the argument map of item 29.8: the route read them, the list
  did not say so, so an agent could not find them.
- **Found by the before/after jobs of item 29.8, fixed:**
  - insert.chart (and build_workbook's `charts[].data`) given a range of several areas ("A1:A9,D1:D9") charted the first area only,
    without a word: refused, naming the way (one block, or chart.setSeries for columns apart). Excel's chart from separate columns is
    the platform's ledger point 29.8.3 — done, below: such a range is now charted as Excel charts it.
  - A filter set on a table's cells (data.filterBy) was saved with its rows hidden and no filter: the model keeps it as the sheet's
    filter, which is never written over a table; its criteria now go in the table's own `autoFilter`, as Excel keeps them.
  - A batch warned "named no sheet" for a workbook-wide operation (edit.replace, a defined name whose refersTo names its sheet): only
    an operation that names cells (range, cell, rows, cols) is warned now.
  - list_commands {search} also returned the MCP's format.range for any search containing "format": it matches as the engine's
    entries do (a substring of its id or label).
  - The instructions give the common commands' key parameters (the conditional-format rule, a chart's anchor `at` and titles,
    chart.set / chart.setSeries, both forms of a sort key) and say to look one up with list_commands {search}, not the whole list.
- **`documents_touched`** on every answer that opened, closed, saved or changed a workbook: `{opened: [{document, path}], closed, saved: [{document, path}],
  changed}` (from each document's revision and saves, before and after the call). The platform tracks the documents from it.
  An opened workbook carries its file (`{document, path}`: none for a new one, the saved file for one built with `path`), so a
  supervisor knows which file a document is on from the answer, not from the tool that opened it.
- **Found by the blind review of item 29.8, fixed:**
  - `documents_touched.active`: the workbook active after the call, when the call changed which one is (a new or opened workbook, a
    close that left another active). A supervisor knows which document a call without `document` acts on from the answer.
  - An error answer carries `documents_touched` too (a call that failed part-way, when it changed something).
  - `_meta["whiq/reads_when"]` on execute and batch: the commands that only read (`agent::READ_COMMANDS`: cell.get,
    formulas.evaluate, formulas.functions, edit.find, review.listComments — the commands of the read-only tools they replaced). The
    platform lets a planning chat and its read-only advisor run them; each is tested to change no workbook.
  - The `commands` file map lists pageLayout.background (`path`).
  - The round-trip check on open compares docProps/app.xml: a save that lost Manager or HyperlinkBase said nothing; only Excel's own
    statistics (application, version, the sheet names list, …) read as not lost.
  - `save` to a .pdf with `sheet` prints that sheet (it printed the active one); to a .tsv it writes tabs (it wrote commas).
  - The check on open cost a 6.8 MB, 200,000-row workbook 16 s and 1 GB (the open alone: 3.8 s, 255 MB): it read the workbook a
    second time, and listed every cell's attributes to count the string cells. It now saves the workbook the open read (a file
    already open with changes is read again) and counts as it reads: 9.6 s and 258 MB; a 20,000-row one 0.9 s against 0.4 s.
- **`would_drop`** (owner, D2 A): `open` of an .xlsx or .xlsm says what a save would drop (the round-trip check, run on open) and how
  to proceed in `next_step`; nothing when nothing would. `roundtrip_check` and `list_jobs` (`job_status` without a job_id) are gone.
  The check now reads what a save writes otherwise and loses nothing as not lost: empty containers, default print settings, inline
  strings moved to the shared table, blank cells with the default look, empty rows, column ranges merged or split and widths by the
  pixels they draw, cell formats resolved through fonts, fills, borders and number formats (an ARGB colour by its RGB, the automatic
  colour, a built-in number format by its code, "true" as "1", the font's family and charset hints), `_xlnm._FilterDatabase` names,
  the calculation chain, parts renamed (by relationship), the default slicer and timeline styles, a pane's selection, a PivotTable's
  laid-out rows and columns when the cache is refreshed on open, and the saving app's own bookkeeping (Excel's absPath and revision
  pointer, LibreOffice's settings). Measured on 40 real workbooks: 37 report nothing (3 are text named .xlsx: nothing to check); on
  the PivotTable fixtures it reports Excel's 2010 PivotTable options (`x14:pivotTableDefinition`, e.g. `hideValuesRow`) and a
  hidden-items filter on a field of no axis, which a save drops (ledger 29.8.1). The core properties language, revision, category
  and contentStatus, which a save dropped, are kept now.
- **Instructions** (`agent::INSTRUCTIONS`) carry what every tool shared (documents and handles, OLD_ copies, the roots, jobs, the
  command door) and the common commands; each argument keeps one line.
- **The remote backend** reconnects before it sends on a connection the app closed since the last call (it restarted), instead of
  sending into it and answering that the app did not answer (`backend::open`); the test `remote_backend_over_tcp` waits for the
  fake app to hang up (it raced before).
- **A command that changes nothing is a read**: its long answer pages by size with `continue_from`, as the read tools it replaced
  did (list_comments, list_functions, get_cell), instead of the list rule of a call that changes something (25 shown, the rest in a
  file). It is known by its effect: the call touched no workbook.
- Tests: `tests::a_command_that_reads_answers_as_the_read_tool_did`, `tests::answers_say_which_documents_a_call_touched`, `roundtrip::tests::what_a_save_writes_otherwise_is_not_a_loss`,
  contract `open_says_what_a_save_would_drop`; every earlier test rewritten to the tools and commands above, its assertions kept.

## Items 29.8.1 and 29.8.3: pivot options kept, charts from areas apart (2026-12-01)

- **29.8.1 — a pivot table's Excel 2010 options and the hidden items of a field in no area** were dropped by a save (`open` named
  both in `would_drop`). The `x14:pivotTableDefinition` extension's attributes (the ten of MS-XLSX's CT_PivotTableDefinition:
  hideValuesRow, fillDownLabelsDefault, visualTotalsForSets, calculatedMembersInFilters, altText, altTextSummary, enableEdit,
  autoApply, allocationMethod, weightExpression) are kept on the pivot (`x14_options`) and written back; its child elements (what-if
  edits, Excel 2010 conditional formats) are not, and the read warns so. GridCraft's own drawing of the pivot does not apply
  hideValuesRow (Excel's "Show the Values row"; Microsoft documents it only as the header row that labels several value fields);
  Excel redraws the pivot on open. A field in no area with hidden items (`h="1"`) filters the pivot's records, as in Excel: kept
  (`hidden_items`), applied by the compute, shown by `pivot.get` (`hiddenItems`), changed by `pivot.filter` (null removes it), moved
  into the report filter when the field is added there, and handed to a slicer connected on that field (the slicer owns it).
  A grouped field's hidden items in no area are not kept (a warning says so).
- **29.8.3 — a chart from areas apart**, as Excel makes one from a selection of several ("A1:A9,D1:D9"): insert.chart,
  insert.chartRecommendations, chart.selectData, chart.switchRowColumn and build_workbook's `charts[].data` take one block or areas
  over the same rows (columns side by side) or the same columns (rows one under another), read as one block of their rows and
  columns — its first column (or row) the categories when it holds labels, each other a series, series in rows when it is wider
  than tall, as for one block. A series across areas apart is Excel's union reference ("(Sheet1!$B$2:$B$2,Sheet1!$D$2:$D$2)").
  The chart's source is the areas; it is placed right of the rightmost area. With no `range`, the selection's areas are charted.
  Areas that do not line up, overlap or are on different sheets are refused in words (Excel charts a selection of several areas
  only when it forms a rectangle). Before, such a range was refused (29.8), and before that charted from its first area only.
  - Found on the way, fixed: a range whose areas each name the sheet ("S!A1:A9,S!D1:D9") was read as a sheet named "S!A1:A9,S"
    by every command (`target_sheet`, `target_ranges`): each area's sheet is its own now; a comma inside a quoted sheet name is
    the name's.
- **From the blind review, fixed:** a range over two sheets ("Sheet1!A1:A3,Sheet2!B1:B3") was acted on at the second area's address
  on the first area's sheet by every command, and a chart took an area naming another sheet from the active one: refused in words
  now (an area without a sheet is on the first area's). A slicer inserted on PivotTables whose field hid items in no area took them
  over without recomputing the PivotTables (they showed the old figures): it recomputes them, and starts from the first linked
  PivotTable that hides items. A slicer deleted, or disconnected from a PivotTable, took its filter with it: its selection now stays
  on the PivotTable as the field's filter (in an area or a report filter) or its hidden items (in no area), as Excel leaves it.
- Tests: xlsx `pivot_tests` (two literals), mcp `tests_v076::a_pivot_keeps_its_2010_options_and_the_hidden_items_of_a_field_in_no_area`
  (with a slicer taking the hidden items over and giving them back),
  engine `tests::a_chart_from_areas_apart_is_made_as_excel_makes_it`, mcp `tests` (areas that do not line up refused; build_workbook
  charts areas apart).

## Item 29.8.4: Excel templates named and checked (2026-12-01)

- `open` and `save` name the Excel templates .xltx and .xltm, which they open and save (keeping the template content type); the
  refusal of a file it cannot read lists them too.
- `open` of an .xltx or .xltm says what a save would drop (`would_drop`), as for .xlsx and .xlsm: the check skipped templates.
- Test: the contract's `open_says_what_a_save_would_drop` opens plain .xltx / .xltm templates (nothing to say) and the what-if
  workbook as an .xltx (fixture `pivot-whatif.xltx`, made by `make_pivot_whatif.py`): its pivotChanges are named.

## Item 30: upstream fixes taken, and faults of ours fixed (2026-12-04)

- Upstream picks and ports: a formula's text constant over 255 characters saved as constants joined (#3673); B1/B2 calendar
  prefixes, Hijri dates (#1918); a subtraction within Excel's 15 significant digits of zero is 0; `!` kept in a table column name
  (c39d2ad1); lookups and SORT/SORTBY/Data > Sort compare numbers exactly, as Excel (d1769570, ee9060fa); Excel 2010 conditional
  formats read and written (#717); GETPIVOTDATA (#284, with this fork's report index, its 126 field/item pairs marked as a necessary
  limit under item 26 rule 6) and PivotTables moving with inserted and deleted rows and columns (a6aa53cb).
- A CSV in Windows-1256 reads as Arabic, the code page told from its bytes (owner: detect from the bytes).
- Legacy formulas (upstream #417, ca39b5ab, ported): a formula saved without dynamic-array metadata (`cm`) opens with Excel's implicit
  `@` where Excel intersects, calculates like Excel, and is saved back without the implied `@` and without `cm`. The function facts
  come from the engine through `gridcraft_xlsx::set_functions` (`engine::io::XLSX_FUNCTIONS`: built in = what the calculator knows,
  its special functions included), which replaces this fork's `set_function_oracle`; `read_xlsx_with`/`write_xlsx_with` take them
  explicitly. This fork's reader collects the legacy cells while reading and rewrites them a sheet at a time after the names, a sheet
  the read put on disk going back to disk after; a name's formula is read as a cell formula (this fork has no top-level-comma union
  for names, upstream #728). Upstream's numbers in the analysis (16384 nodes, depth 256) come as upstream wrote them.
- Behaviour taken from upstream over this fork's v0.7.6 rule: a function GridCraft does not know is what Excel treats as a
  user-defined function, which may return an array, so `=VLOKUP(A1,A1:B2,2,FALSE)` typed without `@` is saved as a dynamic-array
  formula (`cm`), and `=@VLOKUP(…)` as a plain one; its range argument is still not taken for a single value (the v0.7.6 fault).
  Test: `an_unknown_function_is_saved_as_excel_saves_a_user_defined_one`.
- Release: the fonts come from this fork's `craft-fonts` branch (storytold/craft-fonts 4391305, tree 93881ff, checked at build).
- Blind review, judged and fixed: (1) a Western Windows-1252 CSV with standalone symbols (€ £ °) was read as Arabic: only a word
  holding a byte that is an Arabic letter in Windows-1256 (and an accented letter in 1252) counts as Arabic now; (2) a file opened
  without a session (`gridcraft-cli check`) read legacy formulas with the default function facts and gave GETPIVOTDATA #REF!: the
  engine now passes its function facts on every read and write (`read_xlsx_with`, `read_xlsx_file_with`, `write_xlsx_with`,
  `write_xlsx_into_with`; the process-wide setting is gone) and registers the report index on every open; (3) the "cancels to zero
  at 15 digits" rule applied to every + and − inside a formula: it applies only to the formula's final operation, as Excel does
  (Microsoft KB 78113: `=1*(.5-.4-.1)` is -2.78E-17), and numbers far apart are told without formatting them; (4) a formula the
  file marks dynamic (`cm`) whose analysis could not finish was saved without the mark: `Formula::dynamic` keeps the file's mark
  (upstream's design); (6) the rewritten legacy formulas keep no parse in memory, and a dxf stating the default protection keeps
  it on save (the part of upstream #717 left out). (5) Upstream's two analysis bounds (depth 256, 16384 nodes) are put to the owner.

## Item 63.3 (2026-12-09): `build_workbook` removed; Select Data › Add; a sheet prefix the command cannot honour

- **`file.build` / `build_workbook` / CLI `gridcraft-cli build` removed** (owner, 2026-12-09, White Hat IQ ledger item 63.3:
  "remove all 3 'build' tools from each engine"). It made a whole workbook from a JSON spec of the platform's own; the agent makes
  the same workbook Excel's way — `new`, then ONE `batch` of the engine's commands (`range.setValues`, `home.numberFormat`,
  `home.columnWidth`, `insert.table`, `insert.chart`, `chart.setSeries`, `view.freezePanes`, `file.properties` …), then `save`.
  `crates/engine/src/cmd/looks.rs` went with it; `build.rs` keeps `formulas.recalculate`. Test:
  `authoring::a_workbook_made_with_new_and_one_batch` (the five chart kinds with a combo on a secondary axis, the frozen header,
  cached values, the table, the AutoFilter, the number formats, the author and the title, `check` passing — what
  `build_workbook_with_native_charts` checked).
- **`chart.setSeries` adds a series** (Excel's Select Data › Add): `series` one past the last adds one (it needs `values`), so a
  chart is built series by series from its own ranges. And a scatter series takes its Format Data Series › Line and Marker:
  `line`, `markers`, `lineWidth` (points, 0.25 to 20 as `insert.chart`'s), which only `build_workbook`'s per-series spec gave; a
  series added to a scatter takes the first series' line and markers; on another chart they are refused. Tests:
  `tests_v076::chart_set_series_one_past_the_last_adds_a_series_as_select_data_does`, `authoring::scatter_charts_are_solid_lines_per_series`.
- **A sheet prefix on a command that works on the active sheet is refused** (fault found 2026-12-09: `data.sortAscending` /
  `Descending`, `data.filter`, `data.removeDuplicates`, `data.subtotal`, `formulas.autoSum`, `formulas.createFromSelection`,
  `data.fromTable` and `pageLayout.printArea` dropped `Other!` from their `range` and used the active sheet's cells).
  `cmd::active_range` refuses it in words with the next step (select the range first), as `cell_param` already did for cells.
  `execute` / `batch` `data.sort` selects a range on another sheet first, as `data.filterBy` does and as Excel's sort does. Tests:
  `other_sheet_prefix_is_error` (MCP), contract `item26_arguments_do_what_they_say_or_are_refused`.

## Item 63 review (2026-12-09): chart data on another sheet; series checked; names as text; spans; table formulas as Excel stores them

- **A chart's data from its own sheet** (`insert.chart {sheet, range}`): the data is read from the sheet `range` names and the chart
  goes on `sheet` (default: the range's sheet), as Select Data takes another sheet's range. It read `sheet`'s cells at the same
  addresses.
- **A series' `values` / `categories`** (`chart.setSeries`, `insert.chart`'s `series`) are a range, areas in brackets, a defined name
  or an array; anything else is refused in words (it was stored as written and saved as a broken reference).
- **A series `name`** is text as written ("FY24", "P80" — they read like cells and were saved as references to them), or "=" and a
  cell ("=Sheet1!$B$1"), as Select Data's Series name box; `inspect` shows names the same way.
- **Column / row spans with a sheet** ("Sheet1!B:B"): taken for the active sheet; another sheet is refused with the next step
  (`sheet.activate`, then the command) — they were refused as "not a range". A cell on another sheet is refused with the same step.
- **Structured references inside a table** are saved with the table's name (`tbl_boq[[#This Row],[qty]]`), in cells, calculated
  columns and totals, as Excel stores them; `[@qty]` is how Excel shows them, not how it stores them.
- **Row autofit** resets every row of the span with a height of its own and fits the rows that hold cells; it stopped after the first
  100,001 rows of a span without a word. **home.defaultWidth** refuses a width outside Excel's range (it was clamped).
- Tests: `item63_review_charts_spans_and_tables` (mcp), `structured_references_in_a_table_are_saved_with_its_name` (xlsx); the
  upstream `this_row_references_are_written_in_long_form` now expects the calculated column with the table's name.

## Item 64 (2026-12-10): `write_range` removed; names as listed, others refused in words

- **`write_range` removed as a tool** (finding B3, owner 2026-12-10): it was the command `range.setValues {range, values}` under a
  second name (the route ran exactly that). The instructions name `range.setValues` among the common commands, with its example.
- **Rule A (owner, 2026-11-28), names as listed**: a tool, a command or an argument by its exact name. Tool aliases (`status`,
  `load`, `run`, `setValues`…), names in another case or spelling (`readRange`, `HOME.BOLD`), argument synonyms (`file` for
  `path`, `data` for `values`…) and an unknown argument (it was dropped with a warning and the call went on) are refused with the
  closest names (`not_found` for a tool or command, `invalid_argument` for an argument), and nothing is done. `continue_from` stays
  the reading tools' continuation (item 26); `keep_going` is no longer read as `keepGoing`. Sheet names stay case-insensitive, as
  Excel reads them.
- Tests: `contract::tests::names_are_taken_exactly`, `arguments_are_taken_by_their_names_and_others_refused`; `tests.rs` (an
  unknown argument, a tool and a command in another spelling refused); `mcp_contract` `names_and_arguments_are_taken_as_listed`;
  every test that wrote with `write_range` writes with `range.setValues`; `smoke.sh` expects the unknown argument refused.
- **One shape for a list, found by item 64's before / after test.** `list_commands` and `formulas.functions` answered a bare array
  when the whole list fitted (wrapped by MCP as `result`) and `{items, total, offset, …}` when paged: an agent that paged once met
  two shapes for one tool and searched again. Now always `{items, total, offset}`, with `continue_from` when more follow.
- **Item 64's blind review.** `overwrite` is an argument of the tools that write a file (save, render, render_preview, and now execute
  and batch, whose exports — file.exportCsv — took it only as a global argument), refused on any other (it was a common argument every
  tool took and most ignored). Test: `overwrite_only_where_a_tool_writes`; the CLI's MCP test uses the tools of now.
- **Item 64.3 (owner, 2026-12-10).** list_commands takes `query` (it was `search`), with `offset`, `limit`, `continue_from`, as the
  five engines now do. Test: the contract's list_commands paging and the refusal of `search`.

## Item 68 (2026-12-12): Save as Web Page of a range, as Excel's "Selection"

- **file.exportHtml {path, sheet?, range?}**: a range (Excel's Save as Web Page › Selection), else the sheet's used range, as one
  table with the columns' widths (`<col>`) and each cell's font, borders, wrapping and vertical alignment, as Excel writes its page
  — the page Word's Insert Text from File and PowerPoint's Paste take as a table. A merged area spans what of it lies in the range.
- **Gridlines are not borders**: the web page and a copy's HTML drew a grey border round every cell; Excel's have none.
- **Copies, their HTML, a paste's HTML and a web page are bounded by the memory budget**, said in words: a copy over 2,000,000 cells
  was cut to its first 2,000 rows by 1,000 columns without a word (the answer named the whole range); a copy's HTML stopped at 10,000
  cells or 4 MB, a paste read HTML up to 16 MB, a web page stopped at 100,001 rows — none of them agreed. Now a copy larger than the
  budget is refused naming the used range, its HTML left out is said, a paste's HTML too large to read is said, and a web page larger
  than the budget is refused with nothing written.
- The unknown-parameter check counted a key as documented wherever its name appeared as a word in the command's parameter text:
  `sheet.activate {"name": …}` (its text says `{sheet: index | name}`) passed and did nothing. A key now counts only where the
  parameter list names it as a key.
- A save that becomes the workbook's file keeps the times it wrote (created, modified) on the document: the next save gave it a new
  creation time, and opening the file again warned that a save "would drop" both.
- Only GridCraft's own recovered files (`.xlsx`) are listed.
- automate.runScript read its file's size past the read-root check (the file-system guard test failed): through `io::file_len`.

Review fixes (blind review, item 68):
- A range named on another sheet (`"Two!A1:G40"`) exports that sheet's cells (it exported the active sheet's); an unknown sheet is
  refused; `sheet` and a range on another sheet together are refused. Whole columns or rows (`"A:C"`) are the part of them that holds
  data, as a copy takes them. Both for file.exportHtml and file.exportCsv.
- A merged area whose first row or column is hidden is written from its first shown cell (it was left out); the answer counts the rows
  and columns written and notes the hidden ones left out, as Excel leaves them out.
- `file.properties {}` reads them without marking the workbook changed (a save then stamped new times).
- `edit.paste {html}` alone pastes the HTML table's cells (it pasted our own clipboard, or "Nothing to paste.").

## Item 78 (2026-12-14): faults the platform's test agents found

- `edit.paste {path}`: a file holding what would be on the clipboard (a web page, or tab-separated .txt / .tsv), as DeckCraft's Paste takes
  it (the engines share no clipboard, so a file carries it). A CSV, a workbook, a document, JSON or a picture is refused naming the door
  that takes it. `path` was not a parameter, and the refusal said only "Nothing to paste.".
- A parameter a command does not read, or one of the wrong type, is named even when the command fails, with the command's own answer
  after it (both were checked only on a command that succeeded).
- `data.fromTextCsv` keeps the number formats the CSV reader gives (dates, times, percentages), as `open` keeps them: an ISO date came in as
  its serial in General.
- Opening a CSV enters a field that starts with "=" and reads as a formula as a formula, as Excel does, and the answer says how many; one
  that does not read stays text, said too (they were kept as text without a word).
- Row AutoFit leaves merged cells out, as Excel's AutoFit does, and a merge fits its rows again: a wrapped title merged across a row was
  measured in its first column alone and saved 270 pt high.
- `edit.formatPainter` names its source (`range`) and pastes in one call with `apply`; a target may name its sheet; a target that is not a
  range is refused in words (it was taken as a new pick-up); each step says what it did (`picked_up`, `from` / `applied`), where both
  answered null. A paste over 2,000,000 cells is refused in words (it was cut there without a word; the number is item 76's to settle).
- `render` of a range takes `max_pixels` (the merged tool listed it, and a range with it was refused).
- A batch names a failed, cancelled or warned operation by its index, as `results` and `failed_at` give it (`commands[8]`); it said
  "operation 9" for result 8.
- A save over an existing file says the rename once: `previous_files_renamed` and one `notice` (a warning said it a third time).
- `open` and `save` keep a relative path's place in the read or write root on the workbook and name it so (the answer named it under the
  process's working folder, where no such file is). Opening an HTML file is refused naming `edit.paste {path}`.
- (review) A pasted file is decoded as the CSV reader decodes (a byte-order mark, UTF-8, else its code page); a table's cells spanning
  rows keep the columns of the cells beside them, and spanned cells are pasted merged, as Excel pastes them; a page of several tables
  says the first was pasted. The unknown-parameter check runs only on a command that ran (a failed one had not read every real
  parameter yet: ledger item 83 is the check before running); an empty clipboard names the ways in. From Text/CSV loads values, as
  Excel's does: a field that would be read as a formula stays its text, said (one that was not a formula stopped the import). Opening a
  CSV takes "+" and "-" formulas as Excel does. Format Painter keeps an earlier pick-up when a paste is refused, and `sticky` with a
  paste keeps or ends sticky mode. Argument errors name the tool as the agent called it; `max_pixels` is refused under its own name; a
  web archive (.mht) is refused naming the way.
- (owner, 2026-12-15) Paste of a web page (`html`, or `path` to one) pastes the whole page in order, as Excel does: each heading,
  paragraph or list item a row in the first column, every table in its own rows (merged cells merged, numbers kept), a table nested in
  a cell as that cell's text; its title, scripts and styles are not pasted. Only its first table was pasted, the rest said.
