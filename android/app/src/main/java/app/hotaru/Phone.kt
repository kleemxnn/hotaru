package app.hotaru

import java.security.MessageDigest

// The phone as a computer's microphone (PROTOCOL.md: Phone as a microphone): the computer shows a
// code, we type it, and both go into the room made from it. We join voice there; the computer
// uses our voice as its microphone in whatever room it's in.

/** No 0/O or 1/I to mix up (the desktop's phone.rs). */
private const val CODE_CHARS = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789"

/** The code as typed ("k7qf m2xa" → "K7QFM2XA"), or null if it can't be one. */
fun micCode(text: String): String? {
    val c = text.filter { it.isLetterOrDigit() }.uppercase()
    return if (c.length == 8 && c.all { it in CODE_CHARS }) c else null
}

/** As shown on the computer: "K7QF-M2XA". */
fun showMicCode(code: String): String = if (code.length == 8) code.take(4) + "-" + code.drop(4) else code

/** The code's room: "phone-mic." and a key made from the code (the same on the computer). */
fun micLink(code: String, server: String = DEFAULT_SERVER): RoomLink? {
    val c = micCode(code) ?: return null
    val hash = MessageDigest.getInstance("SHA-256").digest("hotaru phone mic $c".toByteArray())
    return RoomLink("phone-mic." + b64url(hash.copyOf(16)), "phone-mic", server)
}
