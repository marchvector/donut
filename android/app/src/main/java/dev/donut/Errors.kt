package dev.donut

import uniffi.donut_ffi.DonutException
import uniffi.donut_ffi.EnrolException

/**
 * An error as a person should read it (mirrors iOS TerminalController.describe). UniFFI's Kotlin
 * exceptions have debug messages ("user=tyler", "detail=can't reach…", "expected=…, got=…"), so
 * `e.message` must never reach the screen: the host screen said "user=tyler" for a refused key.
 */
fun describe(e: Throwable): String = when (e) {
    is DonutException.AuthRejected -> "The host refused this phone's key for ${e.user}. Add it to ~/.ssh/authorized_keys."
    is DonutException.HostKeyMismatch -> "Host key changed: expected ${e.expected}, got ${e.got}. " +
        "This can mean the host was reinstalled, or someone is in the middle. Not connecting."
    is DonutException.HostKeyUnpinned -> "The host's key isn't confirmed yet (${e.fingerprint}): open the host to check it."
    is DonutException.Network -> e.detail
    is DonutException.Key -> e.detail
    is DonutException.Closed -> "The connection closed."
    is EnrolException.Invalid -> "Not an enrolment code: ${e.reason}"
    is EnrolException.TooNew -> "This code is newer than the app (v${e.version}); update donut."
    else -> describe(e)
}
