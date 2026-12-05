# ImageBear quality gate. `make gate` is the check every change must pass.
.PHONY: gate branding branding-test clippy test release install

gate: branding branding-test clippy test

branding:
	bash .github/scripts/check-branding.sh

branding-test:
	bash .github/scripts/test-check-branding.sh

clippy:
	cargo clippy --offline --all-targets -- -D warnings

test:
	cargo test --offline

release:
	cargo build --offline --release

# Linux desktop install. Override PREFIX or DESTDIR for packaging.
PREFIX ?= /usr/local
DESTDIR ?=

install: release
	install -Dm755 target/release/imagebear $(DESTDIR)$(PREFIX)/bin/imagebear
	install -Dm644 packaging/imagebear.desktop $(DESTDIR)$(PREFIX)/share/applications/imagebear.desktop
	install -Dm644 packaging/application-x-imagebear.xml $(DESTDIR)$(PREFIX)/share/mime/packages/imagebear.xml
	install -Dm644 assets/imagebear-icon.png $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/imagebear.png
	install -Dm644 assets/imagebear-icon.svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/imagebear.svg
	-update-desktop-database $(DESTDIR)$(PREFIX)/share/applications 2>/dev/null
	-update-mime-database $(DESTDIR)$(PREFIX)/share/mime 2>/dev/null
