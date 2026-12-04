# Verbatim: build, bundle, install. `make install` is the one command from a clean checkout.
PREFIX ?= $(HOME)/Applications
APP := build/Verbatim.app
BIN := target/release/verbatim
ID  := com.aashishg.verbatim
# The stable local identity from scripts/signing-identity.sh when it exists (TCC grants then survive
# rebuilds), otherwise ad hoc.
SIGN_NAME := Verbatim Local Signing
SIGN := $(shell security find-certificate -c "$(SIGN_NAME)" >/dev/null 2>&1 && echo "$(SIGN_NAME)" || echo -)
# The installed app may be in use: never replace or stop it while it is (a window on screen,
# or activity in the last 60 s). FORCE=1 skips the check.
GUARD = env -u VERBATIM_INSTANCE $(BIN) install-check || [ "$(FORCE)" = 1 ]
# Quit the installed app and wait until it is gone, so the new one doesn't see a second instance.
STOP = pkill -x verbatim 2>/dev/null; for i in $$(seq 50); do pgrep -x verbatim >/dev/null || break; sleep 0.1; done

.PHONY: all build app install uninstall test clean signing-identity

all: app

build:
	cargo build --release --locked

test:
	cargo test --release --locked

app: build
	@rm -rf $(APP)
	@mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	@cp $(BIN) $(APP)/Contents/MacOS/verbatim
	@cp packaging/Info.plist $(APP)/Contents/Info.plist
	@cp packaging/AppIcon.icns $(APP)/Contents/Resources/AppIcon.icns
	@codesign -f -s "$(SIGN)" --identifier $(ID) $(APP)
	@echo "Signed with: $(if $(filter -,$(SIGN)),ad hoc (grants reset on each install; see scripts/signing-identity.sh),$(SIGN))"
	@echo "Built $(APP)"

install: app
	@$(GUARD)
	@$(STOP)
	@mkdir -p "$(PREFIX)"
	@rm -rf "$(PREFIX)/Verbatim.app"
	@cp -R $(APP) "$(PREFIX)/Verbatim.app"
# `open` hands the caller's environment to the app; start it as Finder would, so no test variables or
# agent-session tags leak into the live app.
	@env -i HOME="$(HOME)" USER="$(USER)" LOGNAME="$(USER)" TMPDIR="$$TMPDIR" PATH=/usr/bin:/bin:/usr/sbin:/sbin /usr/bin/open "$(PREFIX)/Verbatim.app"
	@echo "Installed $(PREFIX)/Verbatim.app and launched it (menu bar: keycap icon)."

uninstall: build
	@$(GUARD)
	@$(STOP)
	@rm -rf "$(PREFIX)/Verbatim.app"
	@rm -f "$(HOME)/Library/LaunchAgents/$(ID).plist"
	@echo "Removed the app and its login item."
	@echo "Kept: ~/Library/Application Support/Verbatim (history: recordings and transcripts), ~/.config/verbatim (settings), ~/.config/voice/phrases.txt (shared vocabulary), ~/Library/Logs/Verbatim.log."
	@echo "Keychain key (if the fallback ever ran): security delete-generic-password -s $(ID) -a <name under [fast] in ~/.config/verbatim/config.toml>"

clean:
	cargo clean
	rm -rf build

signing-identity:
	@scripts/signing-identity.sh
