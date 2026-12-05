package dev.donut

import android.net.Uri
import uniffi.donut_ffi.isValidAddress

/**
 * Where a `donut://` link asks to go (ios/Donut/Hosts/HostsScreen.swift `Route` / `parseRoute`).
 * Always under one saved host; the screens are the ones iOS opens for the same path.
 */
data class DeepLink(val hostId: String, val to: Dest) {
    /** The `donut://` form, as parseRoute reads it (kept across a recreate while it waits). */
    fun toUri(): String = "donut://host/$hostId" + when (to) {
        Dest.Host -> ""
        Dest.Shell -> "/shell"
        is Dest.Agent -> "/agent/${to.address}"
        Dest.Files -> "/files"
        Dest.Company -> "/company"
        Dest.Forwards -> "/forwards"
        Dest.Focus -> "/focus"
        is Dest.Chat -> "/chat/${to.address}"
    }

    sealed interface Dest {
        data object Host : Dest
        data object Shell : Dest
        /** The agent's terminal (`hc attach <address>`). */
        data class Agent(val address: String) : Dest
        data object Files : Dest
        data object Company : Dest
        data object Forwards : Dest
        data object Focus : Dest
        /** The agent's conversation (the peek sheet on its chat). */
        data class Chat(val address: String) : Dest
    }
}

/** A UUID in its canonical 8-4-4-4-12 form only (UUID.fromString also takes `1-1-1-1-1`). */
private val UUID_FORM = Regex("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")

/**
 * `donut://host/<uuid>` opens a host; `…/agent/<address>` that agent's terminal; `…/shell` a
 * shell; `…/files`, `…/company`, `…/forwards`, `…/focus`; `…/chat/<address>` the agent's chat.
 * Nothing connects without a saved, pinned host: a link can never start a first connection (and
 * so never asks the user to trust a key it chose). An agent address must pass the core's
 * `isValidAddress` (shell-safe, bounded) before it gets near a command. Anything else: null.
 */
fun parseRoute(uri: Uri, hosts: List<Host>): DeepLink? {
    if (uri.scheme != "donut" || uri.host != "host") return null
    // Decoded, empty segments dropped (as iOS's pathComponents).
    val parts = uri.pathSegments.filter { it.isNotEmpty() }
    val first = parts.firstOrNull()?.takeIf { it.length == 36 && UUID_FORM.matches(it) } ?: return null
    val host = hosts.firstOrNull { it.id.equals(first, ignoreCase = true) && it.pin != null } ?: return null
    fun address(): String? = parts.drop(2).joinToString("/").takeIf { parts.size >= 3 && isValidAddress(it) }
    val to = when (parts.getOrNull(1)) {
        "agent" -> if (parts.size >= 3) DeepLink.Dest.Agent(address() ?: return null) else DeepLink.Dest.Host
        "shell" -> DeepLink.Dest.Shell
        "files" -> DeepLink.Dest.Files
        "company" -> DeepLink.Dest.Company
        "forwards" -> DeepLink.Dest.Forwards
        "focus" -> DeepLink.Dest.Focus
        "chat" -> if (parts.size >= 3) DeepLink.Dest.Chat(address() ?: return null) else DeepLink.Dest.Host
        else -> DeepLink.Dest.Host
    }
    return DeepLink(host.id, to)
}
