package dev.unromfs.extractor

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ErrorReportTest {
    private fun first(message: String) = errorReport(message, "1.1.0", "Marca Modelo", "16").lines().first()

    @Test
    fun tellsAppDeviceAndAndroid() {
        assertEquals("jogo.nsp: ruim\n\nUnromFS 1.1.0\nMarca Modelo\nAndroid 16", errorReport("jogo.nsp: ruim", "1.1.0", "Marca Modelo", "16"))
    }

    @Test
    fun foldersAreCut() {
        assertEquals("…/romfs já existe; escolha outra", first("/storage/emulated/0/Minha Pasta/Jogo/romfs já existe; escolha outra"))
        assertEquals(
            "erro; sobrou …/unromfs-incompleto (negado)",
            first("erro; sobrou /storage/1234-ABCD/a/unromfs-incompleto (negado)"),
        )
        assertEquals("…/romfs já existe", first("/storage/emulated/0/Ana; fotos/Jogo/romfs já existe"))
        assertEquals("…/romfs já existe; sobrou …/dlc", first("/storage/emulated/0/a/romfs já existe; sobrou /storage/emulated/0/a/dlc"))
        assertEquals("jogo.nsp: romfs/sub/b.txt: ruim", first("jogo.nsp: romfs/sub/b.txt: ruim"))
    }

    @Test
    fun everyLineIsCut() {
        val report = errorReport("a\n/storage/emulated/0/x/y: b", "1", "d", "16")
        assertTrue(report, "…/y: b" in report && "emulated" !in report)
    }
}
