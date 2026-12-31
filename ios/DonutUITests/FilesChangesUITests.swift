import XCTest

/// The Files and Changes modules (#75) against testsshd's `changes` scenario, whose repos are real:
/// `DONUT_SCENARIOS=changes scripts/ios-ui-tests.sh`. The focused agent works in work/app/src
/// (space "app"); work/fresh is space "fresh" on branch spike; notes is a plain folder.
extension DonutUITests {
    /// A More-tab module on a phone, the toolbar's side panel on an iPad.
    func openSideModule(_ id: String, file: StaticString = #filePath, line: UInt = #line) {
        let more = app.buttons["shell.tab.more"]
        if more.waitForExistence(timeout: 10) {
            more.tap()
            tapCell("more.\(id)", file: file, line: line)
        } else {
            let side = app.buttons["shell.side.\(id)"]
            XCTAssertTrue(side.waitForExistence(timeout: 10), "no More tab and no \(id) side button", file: file, line: line)
            side.tap()
        }
    }

    /// Pick a folder from a module's folder menu by the end of its path.
    func pickFolder(_ module: String, endingWith suffix: String, file: StaticString = #filePath, line: UInt = #line) {
        let menu = any("\(module).folder")
        XCTAssertTrue(menu.waitForExistence(timeout: 15), "no folder menu", file: file, line: line)
        menu.tap()
        let item = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@ AND identifier ENDSWITH %@", "\(module).folder.", suffix)).firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 10), "no folder ending \(suffix) in the menu", file: file, line: line)
        item.tap()
    }

    /// Files follows the focused agent's folder (work/app/src) with git marks, and a folder picked
    /// from the menu (notes, no repo) shows its files without marks.
    @objc func testInChangesFilesFollowTheFocusedFolderWithGitMarks() {
        openHost()
        openSideModule("files")
        let app_py = any("files.entry.app.py")
        XCTAssertTrue(reveal(app_py, timeout: 20), "Files isn't showing work/app/src")
        let mark = any("files.mark.app.py")
        XCTAssertTrue(mark.waitForExistence(timeout: 20), "app.py has no git mark")
        XCTAssertEqual(mark.label, "changed")
        XCTAssertTrue(labelled("main").exists, "the branch is shown")
        pickFolder("files", endingWith: "/notes")
        XCTAssertTrue(any("files.entry.todo.md").waitForExistence(timeout: 15), "notes/todo.md isn't listed")
        XCTAssertFalse(any("files.mark.todo.md").exists, "no repo: no marks")
        // A file opens the existing editor.
        any("files.entry.todo.md").tap()
        XCTAssertTrue(any("editor").waitForExistence(timeout: 15), "the editor didn't open")
    }

    /// Changes lists the repo's changes with counts, opens a file's diff, and commits after asking;
    /// the list is empty afterwards.
    @objc func testInChangesListsDiffsAndCommitsAfterAsking() {
        openHost()
        openSideModule("changes")
        let count = any("changes.count")
        XCTAssertTrue(count.waitForExistence(timeout: 20), "no change summary")
        XCTAssertTrue(count.label.contains("3 files"), count.label)
        XCTAssertTrue(any("changes.file.src/app.py").exists)
        XCTAssertTrue(any("changes.file.old.txt").exists)
        XCTAssertTrue(any("changes.file.notes/new.md").exists)
        any("changes.file.src/app.py").tap()
        XCTAssertTrue(labelled("hello, donut").waitForExistence(timeout: 15), "the diff isn't git's")
        goBack()

        let commit = app.buttons["changes.commit"]
        XCTAssertTrue(reveal(commit))
        XCTAssertFalse(commit.isEnabled, "no message, no commit")
        let field = any("changes.message")
        field.tap()
        field.typeText("chore: from the phone's \"Changes\"")
        commit.tap()
        // Asked first: cancelling commits nothing.
        XCTAssertTrue(app.staticTexts["Commit all 3 changes?"].waitForExistence(timeout: 5), "no confirmation")
        // iOS 26 on shows the confirm as a popover with no Cancel: a tap outside cancels.
        let cancel = app.buttons["Cancel"].firstMatch
        let outside = app.otherElements["PopoverDismissRegion"].firstMatch
        if cancel.exists { cancel.tap() } else if outside.exists { outside.tap() } else {
            app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap() // between it and the keyboard
        }
        XCTAssertTrue(app.staticTexts["Commit all 3 changes?"].waitForNonExistence(timeout: 5), "the confirm stays up")
        XCTAssertFalse(any("changes.result").exists)
        commit.tap()
        let confirm = app.buttons["Commit 3 files"].firstMatch
        XCTAssertTrue(confirm.waitForExistence(timeout: 5))
        confirm.tap()
        let result = any("changes.result")
        XCTAssertTrue(result.waitForExistence(timeout: 30), "no commit result")
        XCTAssertTrue(result.label.hasPrefix("Committed "), result.label)
        XCTAssertTrue(any("changes.clean").waitForExistence(timeout: 15), "the tree isn't clean after the commit")
    }

    /// Another space's folder is its own repo and branch; a plain folder says it isn't a repo.
    @objc func testInChangesFollowsAPickedFolder() {
        openHost()
        openSideModule("changes")
        XCTAssertTrue(any("changes.count").waitForExistence(timeout: 20))
        pickFolder("changes", endingWith: "/work/fresh")
        XCTAssertTrue(labelled("spike").waitForExistence(timeout: 15), "fresh's branch isn't shown")
        XCTAssertTrue(any("changes.file.Cargo.toml").exists)
        pickFolder("changes", endingWith: "/notes")
        XCTAssertTrue(any("changes.problem").waitForExistence(timeout: 15))
        XCTAssertTrue(any("changes.problem").label.contains("Not a git repository"))
    }

    /// A diff with two hunks draws both: long.txt is edited at lines 3 and 28. A later hunk's lines
    /// once shared ids with the first's in the lazy stack and drew as blank space.
    @objc func testInChangesDiffDrawsEveryHunk() {
        openHost()
        openSideModule("changes")
        XCTAssertTrue(any("changes.count").waitForExistence(timeout: 20))
        pickFolder("changes", endingWith: "/work/fresh")
        let file = any("changes.file.long.txt")
        XCTAssertTrue(file.waitForExistence(timeout: 15), "long.txt isn't listed")
        file.tap()
        XCTAssertTrue(labelled("line 3 is new").waitForExistence(timeout: 15), "the first hunk")
        let second = labelled("line 28 is new")
        XCTAssertTrue(reveal(second), "the second hunk's line doesn't draw")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '@@'")).count >= 2, "two hunk headers")
    }

    /// The per-agent view is kept under Agent edits (the scenario's agent has no transcript, so
    /// the switch only shows when one does; on the repos scenario it is covered by the Changes test).
    @objc func testInChangesShowsNoAgentEditsWithoutATranscript() {
        openHost()
        openSideModule("changes")
        XCTAssertTrue(any("changes.count").waitForExistence(timeout: 20))
        XCTAssertFalse(any("changes.mode").exists, "no agent has a Claude transcript here")
    }

    /// repos.json: alpha-agent has a Claude transcript, so Changes offers Agent edits, the older
    /// per-agent view, which lists the files its session edited.
    @objc func testInReposChangesKeepsAgentEdits() {
        openHost()
        openSideModule("changes")
        let mode = any("changes.mode")
        XCTAssertTrue(mode.waitForExistence(timeout: 20), "no Folder / Agent edits switch")
        app.buttons["Agent edits"].firstMatch.tap()
        let agent = any("changes.agent.alpha-agent")
        XCTAssertTrue(agent.waitForExistence(timeout: 10))
        agent.tap()
        XCTAssertTrue(app.staticTexts["app.py"].waitForExistence(timeout: 15), "the agent's edits aren't listed")
    }
}
