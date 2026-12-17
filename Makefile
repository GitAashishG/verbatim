# One source tree, two product profiles. `make install` builds Verbatim; `make install-dictate`
# builds the internal Dictate app with the same code but its existing bundle ID, paths and labels.
PRODUCT ?= verbatim
PREFIX ?= $(HOME)/Applications
CARGO_BIN := target/release/verbatim

ifeq ($(PRODUCT),dictate)
NAME := Dictate
BINARY := dictate
ID := com.aashish.dictate
FEATURES := --features dictate
INSTANCE_ENV := DICTATE_INSTANCE
SIGN_NAME := Dictate Local Signing
else
NAME := Verbatim
BINARY := verbatim
ID := com.aashishg.verbatim
FEATURES :=
INSTANCE_ENV := VERBATIM_INSTANCE
SIGN_NAME := Verbatim Local Signing
endif

APP := build/$(NAME).app
SIGN := $(shell security find-certificate -c "$(SIGN_NAME)" >/dev/null 2>&1 && echo "$(SIGN_NAME)" || echo -)
GUARD = env -u $(INSTANCE_ENV) $(CARGO_BIN) install-check || [ "$(FORCE)" = 1 ]
STOP = pkill -x $(BINARY) 2>/dev/null; for i in $$(seq 50); do pgrep -x $(BINARY) >/dev/null || break; sleep 0.1; done

.PHONY: all build app dmg install install-dictate uninstall test test-all clean signing-identity

all: app

build:
	cargo build --release --locked $(FEATURES)

test:
	cargo test --release --locked $(FEATURES)

test-all:
	cargo test --release --locked
	cargo test --release --locked --features dictate

app: build
	@rm -rf $(APP)
	@mkdir -p $(APP)/Contents/MacOS $(APP)/Contents/Resources
	@cp $(CARGO_BIN) $(APP)/Contents/MacOS/$(BINARY)
	@sed -e 's/com\.aashishg\.verbatim/$(ID)/g' -e 's/Verbatim/$(NAME)/g' -e 's/verbatim/$(BINARY)/g' packaging/Info.plist > $(APP)/Contents/Info.plist
	@cp packaging/AppIcon.icns $(APP)/Contents/Resources/AppIcon.icns
	@codesign -f -s "$(SIGN)" --identifier $(ID) $(APP)
	@echo "Signed with: $(if $(filter -,$(SIGN)),ad hoc (grants reset on each install; see scripts/signing-identity.sh),$(SIGN))"
	@echo "Built $(APP)"

dmg:
	@scripts/make-dmg.sh

install: app
	@$(GUARD)
	@$(STOP)
	@mkdir -p "$(PREFIX)"
	@rm -rf "$(PREFIX)/$(NAME).app"
	@cp -R $(APP) "$(PREFIX)/$(NAME).app"
	@env -i HOME="$(HOME)" USER="$(USER)" LOGNAME="$(USER)" TMPDIR="$$TMPDIR" PATH=/usr/bin:/bin:/usr/sbin:/sbin /usr/bin/open "$(PREFIX)/$(NAME).app"
	@echo "Installed $(PREFIX)/$(NAME).app and launched it."

install-dictate:
	@$(MAKE) install PRODUCT=dictate

uninstall: build
	@$(GUARD)
	@$(STOP)
	@rm -rf "$(PREFIX)/$(NAME).app"
	@rm -f "$(HOME)/Library/LaunchAgents/$(ID).plist"
	@echo "Removed $(NAME) and its login item; history, settings and logs were kept."

clean:
	cargo clean
	rm -rf build

signing-identity:
	@scripts/signing-identity.sh $(PRODUCT)
