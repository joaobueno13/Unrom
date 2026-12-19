package dev.unromfs.extractor

import org.junit.Assert.assertEquals
import org.junit.Test

class SpeedMeterTest {
    @Test
    fun averagesTheLastSeconds() {
        val meter = SpeedMeter(windowMillis = 2000)
        assertEquals(0, meter.sample(0, 0))
        assertEquals(1000, meter.sample(1000, 1000))
        assertEquals(1000, meter.sample(2000, 2000))
        assertEquals(5500, meter.sample(3000, 12000)) // 11000 bytes over the last 2 s
    }

    @Test
    fun sameInstantIsNotADivisionByZero() {
        val meter = SpeedMeter(windowMillis = 2000)
        meter.sample(5, 0)
        assertEquals(0, meter.sample(5, 100))
    }
}
