package dev.unromfs.extractor

import android.net.Uri
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.test.ext.junit.runners.AndroidJUnit4
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ExtractorScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private fun picked(name: String) = Picked(Uri.parse("content://x/$name"), name)

    private val ready = Selection(rom = picked("jogo.nsp"), out = "/storage/emulated/0/Download/unromfs")
    private var extracted = 0

    private fun show(selection: Selection = ready, state: State = State.Idle, hasAccess: Boolean = true) {
        compose.setContent {
            ExtractorScreen(
                Ui(hasProd = true, hasTitle = false, selection = selection, state = state, error = null),
                Actions(hasStorageAccess = { hasAccess }, extract = { extracted++ }),
            )
        }
    }

    @Test
    fun canExtractNeedsKeysRomAndOutput() {
        assertTrue(canExtract(true, ready, State.Idle))
        assertTrue(canExtract(true, ready, State.Failed("x")))
        assertFalse(canExtract(false, ready, State.Idle))
        assertFalse(canExtract(true, ready.copy(rom = null), State.Idle))
        assertFalse(canExtract(true, ready.copy(out = null), State.Idle))
        assertFalse(canExtract(true, ready, State.Checking))
    }

    @Test
    fun dlcsAreSortedByName() {
        val sorted = sortDlcs(listOf(picked("b.nsp"), picked("C.nsp"), picked("a.nsp")))
        assertEquals(listOf("a.nsp", "b.nsp", "C.nsp"), sorted.map { it.name })
    }

    @Test
    fun extractIsDisabledWithoutRom() {
        show(ready.copy(rom = null))
        compose.onNodeWithTag("extract").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun extractStarts() {
        show()
        compose.onNodeWithTag("extract").performScrollTo().assertIsEnabled().performClick()
        assertEquals(1, extracted)
    }

    @Test
    fun asksForAccessOnOpenAndAgainOnExtract() {
        show(hasAccess = false)
        compose.onNodeWithText("Acesso a todos os arquivos").assertIsDisplayed()
        compose.onNodeWithText("Agora não").performClick()
        compose.onNodeWithText("Acesso a todos os arquivos").assertDoesNotExist()
        compose.onNodeWithTag("extract").performScrollTo().performClick()
        compose.onNodeWithText("Acesso a todos os arquivos").assertIsDisplayed()
        assertEquals(0, extracted)
    }

    @Test
    fun choicesAreLockedWhileRunning() {
        show(state = State.Running(50, 100, 10))
        for (tag in listOf("prod", "title", "folder", "rom", "update", "dlcs", "out", "merge")) {
            compose.onNodeWithTag(tag).performScrollTo().assertIsNotEnabled()
        }
        compose.onNodeWithTag("cancel").performScrollTo().assertIsEnabled()
        compose.onNodeWithText("50%", substring = true).assertIsDisplayed()
    }

    @Test
    fun cancellingCannotBeCancelledAgain() {
        show(state = State.Cancelling)
        compose.onNodeWithTag("cancel").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun doneShowsWarnings() {
        val summary = Summary(6, 2_000_000, true, arrayOf("romfs/sub/b.txt"))
        show(state = State.Done(summary, 2000))
        compose.onNodeWithText("já traz um update", substring = true).performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("romfs/sub/b.txt", substring = true).performScrollTo().assertIsDisplayed()
    }

    @Test
    fun choosingTheRomNeedsAccess() {
        show(hasAccess = false)
        compose.onNodeWithText("Agora não").performClick()
        compose.onNodeWithTag("rom").performScrollTo().performClick()
        compose.onNodeWithText("Acesso a todos os arquivos").assertIsDisplayed()
    }

    @Test
    fun browserShowsNspAndPicksSeveral() {
        val dir = freshDir("browser-test")
        File(dir, "a.nsp").writeText("1")
        File(dir, "b.nsp").writeText("2")
        var picked = emptyList<File>()
        compose.setContent {
            FileBrowser(listOf(Volume("Interna", dir)), dir, Pick.FILES, onFolder = {}, onPick = { picked = it }, onClose = {})
        }
        compose.waitUntil { compose.onAllNodesWithText("a.nsp").fetchSemanticsNodes().isNotEmpty() }
        compose.onNodeWithText("a.nsp").performClick()
        compose.onNodeWithText("b.nsp").performClick()
        compose.onNodeWithText("Usar 2 arquivos").performClick()
        assertEquals(listOf("a.nsp", "b.nsp"), picked.map { it.name })
    }

    private fun game(name: String, rom: String?) = Game(name, null, rom, "/x/up.nsp", 65536, arrayOf("/x/b.nsp", "/x/A.nsp"))

    @Test
    fun scannedGameFillsTheSelection() {
        val s = ready.copy(mergeDlc = true).with(game("Jogo", "/x/base.nsp")) { picked(File(it).name) }
        assertEquals(listOf("base.nsp", "up.nsp", "A.nsp", "b.nsp"), (listOf(s.rom, s.update) + s.dlcs).map { it?.name })
        assertEquals(ready.out to true, s.out to s.mergeDlc)
    }

    @Test
    fun severalGamesAreOffered() {
        var chosen = emptyList<Game>()
        val games = listOf(game("Sem base", null), game("Um", "/x/1.nsp"), game("Dois", "/x/2.nsp"))
        compose.setContent {
            ExtractorScreen(Ui(true, false, ready, State.Idle, null, games = games), Actions(pickGames = { chosen = it }))
        }
        compose.onNodeWithText("falta a ROM base", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Sem base").performClick()
        compose.onNodeWithTag("use-games").assertIsNotEnabled()
        compose.onNodeWithText("Dois").performClick()
        compose.onNodeWithTag("use-games").performClick()
        assertEquals(listOf("Dois"), chosen.map { it.name })
        compose.onNodeWithText("Um").performClick()
        compose.onNodeWithTag("use-games").performClick()
        assertEquals(listOf("Um", "Dois"), chosen.map { it.name })
    }

    @Test
    fun queueMakesOneRequestForEachGame() {
        val s = ready.with(listOf(game("Um: A", "/x/1.nsp"), game("Dois", "/x/2.nsp")))
        assertTrue(canExtract(true, s, State.Idle))
        val requests = s.requests { picked(it) }
        assertEquals(listOf("${ready.out}/Um A", "${ready.out}/Dois"), requests.map { it.out })
        assertEquals(listOf("Um: A", "Dois"), requests.map { it.title })
        assertEquals(1, ready.requests { picked(it) }.size)
    }

    @Test
    fun otherFilesForgetTheFolders() {
        val s = ready.copy(options = Options(exefs = false, folders = setOf("Model")))
        assertEquals(Options(exefs = false), s.with(game("Jogo", "/x/base.nsp")) { picked(it) }.options)
    }

    @Test
    fun foldersArePicked() {
        var picked = emptySet<String>()
        val folders = listOf(Folder(ROOT_FILES, 5), Folder("Model", 10), Folder("Sound", 20))
        compose.setContent {
            ExtractorScreen(Ui(true, false, ready, State.Idle, null, folders = folders), Actions(pickFolders = { picked = it }))
        }
        compose.onNodeWithTag("folder-Sound").performClick()
        compose.onNodeWithTag("use-folders").performClick()
        assertEquals(setOf(ROOT_FILES, "Model"), picked)
    }

    @Test
    fun changedOptionsShowEvenWhenClosed() {
        show(ready.copy(options = Options(romfs = false)))
        compose.onNodeWithTag("romfs").assertDoesNotExist()
        compose.onNodeWithText("Mais opções (alteradas)").performScrollTo().performClick()
        compose.onNodeWithTag("romfs").performScrollTo().assertIsEnabled()
        compose.onNodeWithTag("folders").performScrollTo().assertIsNotEnabled()
    }

    @Test
    fun queueShowsEachResult() {
        show(state = State.QueueDone(listOf(Result("Um", null), Result("Dois", "sem espaço")), 1000))
        compose.onNodeWithText("1 de 2 jogos extraídos").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Dois: falhou").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("sem espaço").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun errorCanBeCopied() {
        show(state = State.Failed("jogo.nsp: ruim"))
        compose.onNodeWithTag("copy-error").performScrollTo().assertIsEnabled()
    }

    @Test
    fun browserPicksTheFolder() {
        val dir = freshDir("browser-folder")
        File(dir, "a.nsp").writeText("1")
        var picked = emptyList<File>()
        compose.setContent {
            FileBrowser(listOf(Volume("Interna", dir)), dir, Pick.FOLDER, onFolder = {}, onPick = { picked = it }, onClose = {})
        }
        compose.onNodeWithText("Usar esta pasta").performClick()
        assertEquals(listOf(dir), picked)
    }
}
