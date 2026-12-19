package dev.unromfs.extractor

/** Average bytes per second over the last [windowMillis]. */
class SpeedMeter(private val windowMillis: Long = 5000) {
    private val samples = ArrayDeque<Pair<Long, Long>>()

    fun sample(millis: Long, bytes: Long): Long {
        samples.addLast(millis to bytes)
        while (samples.size > 2 && samples[1].first <= millis - windowMillis) samples.removeFirst()
        val (firstMillis, firstBytes) = samples.first()
        val elapsed = millis - firstMillis
        return if (elapsed > 0) (bytes - firstBytes) * 1000 / elapsed else 0
    }
}
