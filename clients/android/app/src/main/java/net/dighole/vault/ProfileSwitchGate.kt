// SPDX-License-Identifier: MIT
package net.dighole.vault

internal class ProfileSwitchGate<T> {
    var closing = false
        private set
    private var pending: T? = null

    // A null request closes the current tunnel without starting a replacement.
    fun begin(request: T?): Boolean {
        pending = request
        if (closing) return false
        closing = true
        return true
    }

    fun complete(success: Boolean): T? {
        val request = pending
        cancel()
        return if (success) request else null
    }

    fun cancel() {
        pending = null
        closing = false
    }
}
