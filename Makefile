# PhotoBear quality gate. `make gate` is the check every change must pass.
.PHONY: gate clippy test release install

gate: clippy test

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
	install -Dm755 target/release/photobear $(DESTDIR)$(PREFIX)/bin/photobear
	install -Dm644 packaging/photobear.desktop $(DESTDIR)$(PREFIX)/share/applications/photobear.desktop
	install -Dm644 packaging/application-x-photobear.xml $(DESTDIR)$(PREFIX)/share/mime/packages/photobear.xml
	install -Dm644 assets/photobear-icon.png $(DESTDIR)$(PREFIX)/share/icons/hicolor/256x256/apps/photobear.png
	install -Dm644 assets/photobear-icon.svg $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/photobear.svg
	-update-desktop-database $(DESTDIR)$(PREFIX)/share/applications 2>/dev/null
	-update-mime-database $(DESTDIR)$(PREFIX)/share/mime 2>/dev/null
