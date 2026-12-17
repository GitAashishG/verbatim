//! History window: every recording, newest first, with search, play, copy, re-transcribe, reveal, delete and
//! a JSONL dataset export. The list is loaded when the window opens and dropped when it closes.

use super::*;
use crate::product;

pub struct HistoryWin {
    pub window: Retained<NSWindow>,
    table: Retained<NSTableView>,
    search: Retained<NSSearchField>,
    detail: Retained<NSTextView>,
    play: Retained<NSButton>,
    status: Retained<NSTextField>,
    all: Vec<Entry>,
    rows: Vec<Entry>,
    sound: Option<Retained<NSSound>>,
}

impl Delegate {
    pub(super) fn show_history(&self) {
        let mtm = self.mtm();
        if self.ivars().history.borrow().is_none() {
            let h = self.build_history(mtm);
            *self.ivars().history.borrow_mut() = Some(h);
        }
        self.refresh_history();
        activate_app(mtm);
        if let Some(h) = self.ivars().history.borrow().as_ref() {
            stage(&h.window);
            h.window.makeKeyAndOrderFront(None);
        }
    }

    fn build_history(&self, mtm: MainThreadMarker) -> HistoryWin {
        let (w, h) = (860.0, 560.0);
        let window = window(mtm, &product::app_label("History"), w, h, true);
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        let v = window.contentView().unwrap();
        let t = self.target();
        let top = NSAutoresizingMaskOptions::ViewMinYMargin;
        let left_top = top | NSAutoresizingMaskOptions::ViewMaxXMargin;
        let right_top = top | NSAutoresizingMaskOptions::ViewMinXMargin;

        let search = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            rect(16.0, h - 44.0, 320.0, 28.0),
        );
        search.setPlaceholderString(Some(ns_string!("Search transcripts")));
        unsafe {
            search.setTarget(Some(t));
            search.setAction(Some(sel!(searchChanged:)));
        }
        search.setSendsSearchStringImmediately(true);
        search.setAutoresizingMask(left_top);
        v.addSubview(&search);
        let export = button(
            mtm,
            "Export Dataset…",
            sel!(historyExport:),
            rect(w - 176.0, h - 46.0, 160.0, 32.0),
            t,
        );
        export.setAutoresizingMask(right_top);
        v.addSubview(&export);

        let table =
            NSTableView::initWithFrame(NSTableView::alloc(mtm), rect(0.0, 0.0, w - 32.0, 300.0));
        for (id, title, width) in [
            ("when", "When", 150.0),
            ("len", "Length", 64.0),
            ("status", "Status", 96.0),
            ("text", "Text", 480.0),
        ] {
            let col = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(mtm),
                &NSString::from_str(id),
            );
            col.setTitle(&NSString::from_str(title));
            col.setWidth(width);
            col.setEditable(false);
            table.addTableColumn(&col);
        }
        table.setUsesAlternatingRowBackgroundColors(true);
        table.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle,
        );
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(16.0, 226.0, w - 32.0, h - 282.0),
        );
        scroll.setDocumentView(Some(&table));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        v.addSubview(&scroll);

        let dscroll = NSTextView::scrollableTextView(mtm);
        dscroll.setFrame(rect(16.0, 60.0, w - 32.0, 156.0));
        dscroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let detail = dscroll
            .documentView()
            .unwrap()
            .downcast::<NSTextView>()
            .unwrap();
        detail.setEditable(false);
        detail.setRichText(false);
        detail.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        detail.setTextContainerInset(NSSize::new(4.0, 6.0));
        v.addSubview(&dscroll);

        let mut x = 16.0;
        let mut play = None;
        for (title, action, width) in [
            ("Play", sel!(historyPlay:), 80.0),
            ("Copy", sel!(historyCopy:), 80.0),
            ("Polish", sel!(historyPolish:), 90.0),
            ("Re-transcribe", sel!(historyRetranscribe:), 130.0),
            ("Reveal in Finder", sel!(historyReveal:), 140.0),
            ("Move to Trash", sel!(historyDelete:), 130.0),
        ] {
            let b = button(mtm, title, action, rect(x, 16.0, width, 32.0), t);
            v.addSubview(&b);
            if play.is_none() {
                play = Some(b);
            }
            x += width + 6.0;
        }
        let status = label(
            mtm,
            "",
            rect(x + 8.0, 22.0, w - x - 24.0, 18.0),
            11.0,
            false,
        );
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        status.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        v.addSubview(&status);
        window.center();
        HistoryWin {
            window,
            table,
            search,
            detail,
            play: play.unwrap(),
            status,
            all: Vec::new(),
            rows: Vec::new(),
            sound: None,
        }
    }

    /// Reloads entries from disk (no-op while the window is closed).
    pub(super) fn refresh_history(&self) {
        {
            let mut h = self.ivars().history.borrow_mut();
            let Some(h) = h.as_mut() else { return };
            h.all = history::list();
        }
        self.history_filter();
    }

    pub(super) fn history_filter(&self) {
        let (table, count) = {
            let mut h = self.ivars().history.borrow_mut();
            let Some(h) = h.as_mut() else { return };
            let q = h.search.stringValue().to_string().to_lowercase();
            h.rows = h
                .all
                .iter()
                .filter(|e| {
                    q.is_empty()
                        || e.text().to_lowercase().contains(&q)
                        || e.raw_text
                            .as_deref()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&q)
                        || e.polished_text
                            .as_deref()
                            .unwrap_or("")
                            .to_lowercase()
                            .contains(&q)
                })
                .cloned()
                .collect();
            let total: f64 = h.all.iter().map(|e| e.duration_s).sum();
            let t = total.round() as u64;
            h.status.setStringValue(&NSString::from_str(&format!(
                "{} of {} recordings · {}:{:02}:{:02} of audio",
                h.rows.len(),
                h.all.len(),
                t / 3600,
                t / 60 % 60,
                t % 60
            )));
            (h.table.clone(), h.rows.len())
        };
        // reloadData calls back into the data source, so no borrow may be held here.
        table.reloadData();
        if count > 0 && table.selectedRow() < 0 {
            table.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
        }
        self.history_selection_changed();
    }

    pub(super) fn history_rows(&self) -> NSInteger {
        self.ivars()
            .history
            .borrow()
            .as_ref()
            .map(|h| h.rows.len() as NSInteger)
            .unwrap_or(0)
    }

    pub(super) fn history_cell(
        &self,
        column: Option<&NSTableColumn>,
        row: NSInteger,
    ) -> Option<Retained<AnyObject>> {
        let h = self.ivars().history.borrow();
        let e = h.as_ref()?.rows.get(row as usize)?;
        let id = column?.identifier().to_string();
        let s = match id.as_str() {
            "when" => e
                .started_at
                .get(..16)
                .unwrap_or(&e.started_at)
                .replace('T', "  "),
            "len" => format!(
                "{}:{:02}",
                e.duration_s as u64 / 60,
                e.duration_s as u64 % 60
            ),
            "status" => {
                if e.edited {
                    format!("{} · edited", e.status)
                } else {
                    e.status.clone()
                }
            }
            _ => e.text().replace('\n', " ").chars().take(300).collect(),
        };
        Some(Retained::into_super(Retained::into_super(
            NSString::from_str(&s),
        )))
    }

    pub(super) fn history_selected(&self) -> Option<Entry> {
        let h = self.ivars().history.borrow();
        let h = h.as_ref()?;
        let row = h.table.selectedRow();
        (row >= 0)
            .then(|| h.rows.get(row as usize).cloned())
            .flatten()
    }

    pub(super) fn history_selection_changed(&self) {
        let e = self.history_selected();
        let h = self.ivars().history.borrow();
        let Some(h) = h.as_ref() else { return };
        let text = match e {
            None => String::new(),
            Some(e) => {
                let mut s = e.text().to_string();
                if let Some(polished) = e.polished_text.as_deref() {
                    if e.text() != polished {
                        s.push_str(&format!("\n\n— polished output —\n{polished}"));
                    }
                    s.push_str(&format!(
                        "\n\n— speech-to-text raw —\n{}",
                        e.raw_text.as_deref().unwrap_or("")
                    ));
                } else if e.edited {
                    s.push_str(&format!(
                        "\n\n— speech-to-text output —\n{}",
                        e.raw_text.as_deref().unwrap_or("")
                    ));
                }
                let last = e.versions.last();
                s.push_str(&format!(
                    "\n\n{} · {:.1} s · {}{} · {} version(s){}{}",
                    e.source,
                    e.duration_s,
                    last.map(|v| v.model.as_str())
                        .filter(|m| !m.is_empty())
                        .unwrap_or("not transcribed"),
                    last.and_then(|v| v.polish_model.as_deref())
                        .map(|m| format!(" + {m}"))
                        .unwrap_or_default(),
                    e.versions.len(),
                    last.and_then(|v| v.error.as_deref())
                        .map(|x| format!(
                            " · last error: {}",
                            x.chars().take(160).collect::<String>()
                        ))
                        .unwrap_or_default(),
                    last.and_then(|v| v.polish_error.as_deref())
                        .map(|x| format!(
                            " · polish error: {}",
                            x.chars().take(160).collect::<String>()
                        ))
                        .unwrap_or_default()
                ));
                s
            }
        };
        h.detail.setString(&NSString::from_str(&text));
    }

    pub(super) fn history_play(&self) {
        let mut h = self.ivars().history.borrow_mut();
        let Some(h) = h.as_mut() else { return };
        if let Some(s) = h.sound.take() {
            if s.isPlaying() {
                s.stop();
                h.play.setTitle(ns_string!("Play"));
                return;
            }
        }
        let row = h.table.selectedRow();
        let Some(e) = (row >= 0).then(|| h.rows.get(row as usize)).flatten() else {
            return;
        };
        let path = NSString::from_str(&e.audio_path().to_string_lossy());
        match NSSound::initWithContentsOfFile_byReference(NSSound::alloc(), &path, true) {
            Some(s) => {
                if !hidden_ui() {
                    s.play();
                }
                h.play.setTitle(ns_string!("Stop"));
                h.sound = Some(s);
            }
            None => h
                .status
                .setStringValue(ns_string!("Can't play this recording.")),
        }
    }

    pub(super) fn history_copy(&self) {
        if let Some(e) = self.history_selected() {
            set_clipboard(e.text());
            history::update(&e.id, |x| x.copied = true);
            if let Some(h) = self.ivars().history.borrow().as_ref() {
                h.status
                    .setStringValue(ns_string!("Copied to the clipboard."));
            }
        }
    }

    pub(super) fn history_delete(&self) {
        let Some(e) = self.history_selected() else {
            return;
        };
        let fm = NSFileManager::defaultManager();
        for p in history::remove(&e) {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            let _ = fm.trashItemAtURL_resultingItemURL_error(&url, None);
        }
        self.refresh_history();
    }

    pub(super) fn history_export(&self) {
        let mtm = self.mtm();
        let panel = NSSavePanel::savePanel(mtm);
        panel.setNameFieldStringValue(&NSString::from_str(&format!(
            "{}-dataset-{}.jsonl",
            product::BINARY_NAME,
            &history::now_iso()[..10]
        )));
        if panel.runModal() != NSModalResponseOK {
            return;
        }
        let Some(path) = panel.URL().and_then(|u| u.path()) else {
            return;
        };
        let msg = match history::export_jsonl(std::path::Path::new(&path.to_string())) {
            Ok(n) => format!("Exported {n} transcribed recordings (JSONL; audio stays in place)."),
            Err(e) => format!("Export failed: {e}"),
        };
        if let Some(h) = self.ivars().history.borrow().as_ref() {
            h.status.setStringValue(&NSString::from_str(&msg));
        }
    }
}
