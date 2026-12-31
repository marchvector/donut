package dev.donut.modules.account

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.donut.describe
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import uniffi.donut_ffi.AccountCard
import uniffi.donut_ffi.ClaudeAccounts
import uniffi.donut_ffi.SshSession
import uniffi.donut_ffi.claudeAccountCard
import uniffi.donut_ffi.claudeAccountsPollMs

/**
 * One host's Claude accounts (#74), the twin of ios/Donut/Modules/Account/AccountController.swift:
 * what cswap lists, each account's usage and the account each herdr session uses, read from the
 * core (`SshSession.claudeAccounts()`, one bounded exec of a fixed script). It polls every minute
 * while the card is on screen and stops when it isn't. Switching the default login
 * (`cswap switch <n>`) is asked for by the view, after a confirm.
 */
class AccountController private constructor() {
    var accounts by mutableStateOf<ClaudeAccounts?>(null); private set
    var loading by mutableStateOf(false); private set
    /** Why the last read failed (the last good accounts, if any, still show). */
    var problem by mutableStateOf<String?>(null); private set
    /** The account a switch is under way to. */
    var switching by mutableStateOf<UInt?>(null); private set
    var switchProblem by mutableStateOf<String?>(null); private set
    /**
     * The phone's focused terminal, for `account_card = session`. Phone-local: a pane or agent
     * screen sets it; nothing on the host changes.
     */
    var focused by mutableStateOf<String?>(null)

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var visible = 0
    private var loop: Job? = null
    private var generation = 0

    /** The card is on screen: read now (if due) and every minute until it isn't. */
    fun appeared(session: () -> SshSession?) {
        visible += 1
        if (loop != null) return
        loop = scope.launch {
            val every = claudeAccountsPollMs().toLong()
            while (isActive) {
                val s = session()
                if (s != null && !s.isClosed()) {
                    val last = accounts?.fetchedAtMs?.toLong()
                    if (last == null || System.currentTimeMillis() - last >= every - 1_000) {
                        refreshNow(s)
                        delay(every)
                    } else {
                        delay(5_000)
                    }
                } else {
                    delay(2_000) // not connected yet: look again shortly
                }
            }
        }
    }

    fun disappeared() {
        visible = (visible - 1).coerceAtLeast(0)
        if (visible == 0) { loop?.cancel(); loop = null }
    }

    fun refresh(s: SshSession?) { if (s != null) scope.launch { refreshNow(s) } }

    /**
     * Read the accounts. A read already under way is left alone unless [force] (after a switch,
     * whose answer must not be lost to a poll that started before it); only the newest read's
     * answer is kept, so an older one landing late can't put the old default back.
     */
    private suspend fun refreshNow(s: SshSession, force: Boolean = false) {
        if (loading && !force) return
        val mine = ++generation
        loading = true
        try {
            val read = s.claudeAccounts()
            if (mine == generation) { accounts = read; problem = null }
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (e: Exception) {
            if (mine == generation) problem = describe(e)
        } finally {
            if (mine == generation) loading = false
        }
    }

    /** Make [number] the host's default login, then read the accounts again. */
    fun switchTo(number: UInt, s: SshSession?) {
        if (s == null || switching != null) return
        switching = number
        switchProblem = null
        scope.launch {
            try {
                s.switchClaudeAccount(number)
                refreshNow(s, force = true)
            } catch (e: kotlinx.coroutines.CancellationException) {
                throw e
            } catch (e: Exception) {
                switchProblem = describe(e)
            } finally {
                switching = null
            }
        }
    }

    /** What the card shows for an `account_card` setting. */
    fun card(mode: String): AccountCard? = accounts?.let { claudeAccountCard(it, mode, focused) }

    companion object {
        private val all = mutableMapOf<String, AccountController>()
        /** The host's controller (it outlives the views, so the card doesn't flash empty). */
        fun of(hostId: String): AccountController = all.getOrPut(hostId) { AccountController() }
    }
}
