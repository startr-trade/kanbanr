# kanbanr — convenience targets.
# Layout: api/ (Rust workspace), web/ (React SPA), docker/, skill/, docs/, data/.
#
# Architecture: ONE binary. `kanbanr` is the local writer (the CLI, driven by the skill); it edits
# the data folder directly (git-backed). `kanbanr serve` runs the read-only view daemon over the
# same folder — localhost, no auth, no accounts. Sharing is via git remotes. Docker is optional.

# The board lives BESIDE the repo, not inside it (FEAT-041): a data folder inside a checkout is
# one `git add -A` away from being committed, and a sibling cannot be.
#
# ASK the CLI where it is rather than guessing the folder name. The `.kanbanr` marker is the
# authority, and a board may be named for its owner rather than for the repo — deriving
# `<repo>.kanbanr` was a guess that broke the moment one was renamed. The derivation stays only as
# a fallback for a fresh clone that has no CLI installed yet.
DATA_DIR ?= $(shell kanbanr where 2>/dev/null || echo $(CURDIR)/../$(notdir $(CURDIR)).kanbanr)
SKILLS_DIR ?= $(HOME)/.claude/skills
IMAGE ?= kanbanr:latest

.PHONY: help build test itest ci audit sbom scan-deps scan-image codeql cli web monitor-bundle check-docs install-cli install-skill install serve docker-build docker-up docker-down screenshots clean

help:
	@echo "Targets:"
	@echo "  build         Build the Rust workspace + web SPA"
	@echo "  test          Unit + Docker-less integration, through cargo-nextest when installed (scripts/test.sh; KANBANR_TEST_RUNNER=cargo forces cargo test)"
	@echo "  itest         Packaging smoke: build the image once (kanbanr:itest) + run the Docker smoke test"
	@echo "  ci            Every CI check that can run off GitHub, before a push (scripts/ci-local.sh)"
	@echo "  audit         Supply chain: cargo deny + cargo audit + npm audit (fails on findings)"
	@echo "  sbom          The two CycloneDX SBOMs a release carries, into dist-sbom/ (TAG=, default dev)"
	@echo "  scan-deps     Trivy over the tracked tree: deps, secrets, Dockerfile (fails on any finding)"
	@echo "  scan-image    Trivy over an image as a release scans it (IMAGE=, default kanbanr:ci-local)"
	@echo "  codeql        CodeQL for Rust, TypeScript and the workflows; several minutes"
	@echo "  install-cli   cargo install the one 'kanbanr' binary onto your PATH"
	@echo "  install-skill Symlink skill/kanbanr into ~/.claude/skills/"
	@echo "  install       install-cli + install-skill"
	@echo "  monitor-bundle Pack web/dist as the standalone monitor bundle a release attaches, and check it"
	@echo "  serve         Run the read-only view daemon (serves API + built SPA) on :8080"
	@echo "  docker-build  Build the release CLI in the builder image, then the image that copies it in (IMAGE=)"
	@echo "  docker-up     Stage the release CLI, then build & run the view daemon container via docker compose"
	@echo "  docker-down   Stop the docker container"

build:
	cd web && npm ci && npm run build
	cd api && cargo build --locked --release

test:
	scripts/test.sh

# Packaging smoke: run the real Docker image with the docker CLI and confirm it boots and
# serves the read-only view. Functional coverage is in `make test` (no Docker). The test is
# #[ignore]d, so build the image first.
itest:
	$(MAKE) docker-build IMAGE=kanbanr:itest
	scripts/test.sh --ignored -p kanbanr-cli

# The CLI alone, without the monitor baked in (`make install-cli` builds the monitor first).
cli:
	cd api && KANBANR_ALLOW_BARE_BUILD=1 cargo build --locked --release -p kanbanr-cli

web:
	cd web && npm ci && npm run build

# The standalone monitor bundle a release attaches (FEAT-178): web/dist with the standalone
# config.json, packed and then checked as release.yml checks it. Packs the dist already built
# (`make web` first); TAG names the archive.
TAG ?= v$(shell node -p "require('./web/package.json').version" 2>/dev/null)
monitor-bundle:
	scripts/pack-monitor-bundle.sh web/dist "kanbanr-monitor-$(TAG).tar.gz"
	scripts/check-monitor-bundle.sh "kanbanr-monitor-$(TAG).tar.gz"

# Every CI check that can run off GitHub, on a clean copy of the tracked tree, read from the
# workflow files themselves (FEAT-131). Run it before every push; it ends by listing what only
# GitHub can verify (the macOS and Windows legs, uploads, publishing).
ci:
	scripts/ci-local.sh

# The supply-chain gate deps.yml's supply-chain job runs (FEAT-130): licences, sources, advisories.
audit:
	cd api && cargo deny check
	cd api && cargo audit
	cd web && npm audit --omit=dev
	python3 scripts/check_supply_chain.py

# The SBOMs a release attaches (MNT-004): Rust and monitor npm dependencies, CycloneDX, from the
# lockfiles. Needs cargo-cyclonedx (cargo install cargo-cyclonedx --version 0.5.10 --locked).
TAG ?= dev
sbom:
	scripts/make-sbom.sh "$(TAG)" dist-sbom

# The scanners trivy.yml, release.yml and codeql.yml run, locally (scripts/security-scan.sh). Each
# fails on a finding, where the workflows report: better seen here than on a public Security tab.
scan-deps:
	scripts/security-scan.sh deps

scan-image:
	scripts/security-scan.sh image $(IMAGE)

codeql:
	scripts/security-scan.sh codeql

# Every diagram in the docs is drawn by the pinned Pele the book and the monitor use, and the book's
# copy of Pele is that build (FEAT-203). A diagram that fails renders as nothing, which reads as a
# missing image rather than an error.
check-docs:
	cd web && npm ci && npm run check:docs
	tools/docs/sync.sh
	git diff --exit-code -- docs/guide/project/changelog.md \
		|| { echo "docs/guide/project/changelog.md was stale: synced — commit it" >&2; exit 1; }

# Depends on `web`, because the monitor is compiled INTO the binary (FEAT-084): without the built
# SPA present, build.rs embeds nothing and `kanbanr serve` would quietly have no web view.
install-cli: web
	cd api && cargo install --locked --path crates/kanbanr-cli
	@echo "Installed 'kanbanr'. Set your commit identity once:"
	@echo "  kanbanr identity --name \"You\" --email you@example.com"

install-skill:
	mkdir -p "$(SKILLS_DIR)"
	ln -sfn "$(CURDIR)/skill/kanbanr" "$(SKILLS_DIR)/kanbanr"
	@echo "linked $(SKILLS_DIR)/kanbanr -> $(CURDIR)/skill/kanbanr"

install: install-cli install-skill

# Local (no Docker) monitor: build the SPA then serve it read-only from the one binary.
# KANBANR_UI_DIR is passed deliberately even though the binary now embeds the monitor: during
# development you want the dist you just built, not whatever was baked in at compile time.
serve: web cli
	KANBANR_DATA_DIR="$(DATA_DIR)" \
	KANBANR_UI_DIR="$(CURDIR)/web/dist" \
	KANBANR_BIND="127.0.0.1:8080" \
	api/target/release/kanbanr serve

# The binary is built (in the pinned builder image) and staged first; the image copies it in and
# runs no compiler (MNT-027).
docker-build:
	scripts/pipeline/build-image.sh $(IMAGE)

# Compose cannot run a command to find the board, so pass it in from the same source everything
# else uses — the `.kanbanr` marker, read by the CLI.
docker-up:
	scripts/pipeline/builder.sh cli
	KANBANR_DATA_DIR="$(DATA_DIR)" docker compose -f docker/docker-compose.yml up --build -d
	@echo "kanbanr monitor at http://localhost:18080  (board: $(DATA_DIR))"

docker-down:
	KANBANR_DATA_DIR="$(DATA_DIR)" docker compose -f docker/docker-compose.yml down

# Regenerate docs/images/*.png by driving the live monitor through a Selenium Grid (Docker).
# Needs Docker; starts a temporary `kanbanr serve` if one isn't already running. See
# tools/screenshots/README.md.
screenshots:
	tools/screenshots/capture.sh

clean:
	cd api && cargo clean
	cd tools/screenshots && cargo clean
	rm -rf web/dist web/node_modules editor/vscode/node_modules
