package app.hotaru

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PhoneTest {
    @Test
    fun codesReadTheSameHoweverTyped() {
        assertEquals("K7QFM2XA", micCode("k7qf m2xa"))
        assertEquals("K7QFM2XA", micCode("K7QF-M2XA"))
        assertNull(micCode("K7QF-M2X")) // too short
        assertNull(micCode("K7QF-M2X0")) // no 0 in codes
        assertEquals("K7QF-M2XA", showMicCode("K7QFM2XA"))
    }

    @Test
    fun theLinkIsTheSameAsTheComputers() {
        // the desktop's phone.rs makes this same link from the same code
        assertEquals("https://hotaru-1.onrender.com/#phone-mic.X5qQovfJ5_yRfbl3Jojxhw", micLink("k7qf-m2xa")!!.link)
    }
}
