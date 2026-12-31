import Foundation
import Observation

/// One host's Claude accounts (#74): what cswap lists, each account's usage and the account each
/// herdr session uses, read from the core (`SshSession.claudeAccounts()`, one bounded exec of a
/// fixed script). It polls every minute while the card is on screen and stops when it isn't.
/// Switching the default login (`cswap switch <n>`) is asked for by the view, after a confirm.
@MainActor @Observable
final class AccountController {
    private static var all: [UUID: AccountController] = [:]

    /// The host's controller (it outlives the views, so the card doesn't flash empty).
    static func of(_ hostId: UUID) -> AccountController {
        if let c = all[hostId] { return c }
        let c = AccountController()
        all[hostId] = c
        return c
    }

    private(set) var accounts: ClaudeAccounts?
    private(set) var loading = false
    /// Why the last read failed (the last good accounts, if any, still show).
    private(set) var problem: String?
    /// The account a switch is under way to.
    private(set) var switching: UInt32?
    private(set) var switchProblem: String?
    /// The phone's focused terminal, for `account_card = session`. Phone-local: a pane or agent
    /// screen sets it; nothing on the host changes.
    var focused: String?

    @ObservationIgnored private var visible = 0
    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var generation = 0

    /// The card is on screen: read now (if due) and every minute until it isn't.
    func appeared(session: @escaping @MainActor () -> SshSession?) {
        visible += 1
        guard loop == nil else { return }
        loop = Task { [weak self] in
            let every = Double(claudeAccountsPollMs()) / 1000
            while !Task.isCancelled {
                guard let self else { return }
                if let s = session(), !s.isClosed() {
                    let due = self.accounts.map { Self.nowMs &- $0.fetchedAtMs >= claudeAccountsPollMs() - 1000 } ?? true
                    if due {
                        await self.refresh(s)
                        try? await Task.sleep(for: .seconds(every))
                    } else {
                        try? await Task.sleep(for: .seconds(5))
                    }
                } else {
                    // Not connected yet: look again shortly.
                    try? await Task.sleep(for: .seconds(2))
                }
            }
        }
    }

    func disappeared() {
        visible = max(0, visible - 1)
        if visible == 0 {
            loop?.cancel()
            loop = nil
        }
    }

    /// Read the accounts. A read already under way is left alone unless `force` (after a switch,
    /// whose answer must not be lost to a poll that started before it); only the newest read's
    /// answer is kept, so an older one landing late can't put the old default back.
    func refresh(_ ssh: SshSession, force: Bool = false) async {
        guard force || !loading else { return }
        generation &+= 1
        let mine = generation
        loading = true
        defer { if mine == generation { loading = false } }
        do {
            let read = try await ssh.claudeAccounts()
            guard mine == generation else { return }
            accounts = read
            problem = nil
        } catch {
            guard mine == generation else { return }
            problem = TerminalController.describe(error)
        }
    }

    /// Make `number` the host's default login, then read the accounts again. True when it worked.
    @discardableResult
    func switchTo(_ number: UInt32, on ssh: SshSession) async -> Bool {
        guard switching == nil else { return false }
        switching = number
        switchProblem = nil
        defer { switching = nil }
        do {
            try await ssh.switchClaudeAccount(number: number)
        } catch {
            switchProblem = TerminalController.describe(error)
            return false
        }
        await refresh(ssh, force: true)
        return true
    }

    /// What the card shows for an `account_card` setting.
    func card(mode: String) -> AccountCard? {
        accounts.map { claudeAccountCard(accounts: $0, mode: mode, focused: focused) }
    }

    private static var nowMs: UInt64 { UInt64(Date().timeIntervalSince1970 * 1000) }
}
