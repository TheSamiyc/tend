package app.tend.planner

import android.app.Activity
import android.content.Intent
import android.net.Uri
import androidx.activity.result.ActivityResult
import androidx.documentfile.provider.DocumentFile
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import java.io.File

/**
 * Sync folders on Android.
 *
 * Android gives apps no file paths for shared folders. Instead the person picks a folder once
 * (Storage Access Framework) and tend keeps permission to it. tend's sync works on a plain
 * folder, so before each sync the app copies the sync folder into its own storage ([pull]),
 * and afterwards copies this device's file back ([push]). Called from src/android_sync.rs.
 * It also saves exported files where the person chooses ([saveFile]).
 */
@TauriPlugin
class SafPlugin(private val activity: Activity) : Plugin(activity) {

  /** Let the person pick a folder, and keep access to it across restarts. */
  @Command
  fun pickFolder(invoke: Invoke) {
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).addFlags(
      Intent.FLAG_GRANT_READ_URI_PERMISSION or
        Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
        Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
    )
    startActivityForResult(invoke, intent, "folderPicked")
  }

  @ActivityCallback
  fun folderPicked(invoke: Invoke, result: ActivityResult) {
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      invoke.reject("No folder chosen")
      return
    }
    try {
      activity.contentResolver.takePersistableUriPermission(
        uri, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
      )
      val out = JSObject()
      out.put("uri", uri.toString())
      out.put("name", DocumentFile.fromTreeUri(activity, uri)?.name ?: "")
      invoke.resolve(out)
    } catch (e: Exception) {
      invoke.reject("tend can't keep access to that folder: ${e.message}")
    }
  }

  /** Let the person choose where to save a new file (`name`, `mime`) and write `text` to it. */
  @Command
  fun saveFile(invoke: Invoke) {
    val args = invoke.getArgs()
    val intent = Intent(Intent.ACTION_CREATE_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType(args.getString("mime"))
      .putExtra(Intent.EXTRA_TITLE, args.getString("name"))
    startActivityForResult(invoke, intent, "fileChosen")
  }

  @ActivityCallback
  fun fileChosen(invoke: Invoke, result: ActivityResult) {
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      val out = JSObject()
      out.put("saved", false)
      invoke.resolve(out)
      return
    }
    Thread {
      try {
        val text = invoke.getArgs().getString("text")
        val stream = try {
          activity.contentResolver.openOutputStream(uri, "wt")
        } catch (e: Exception) {
          activity.contentResolver.openOutputStream(uri, "w") // some providers don't offer "wt"
        } ?: throw Exception("can't write the file")
        stream.use { it.write(text.toByteArray(Charsets.UTF_8)) }
        val out = JSObject()
        out.put("saved", true)
        invoke.resolve(out)
      } catch (e: Exception) {
        invoke.reject("couldn't save the file: ${e.message}")
      }
    }.start()
  }

  /** Copy sync.json and every other device's file from the sync folder into `dir`. */
  @Command
  fun pull(invoke: Invoke) {
    inBackground(invoke) { args ->
      val src = folder(args.getString("tree"), args.getString("sub"), create = false)
      val dir = File(args.getString("dir"))
      val own = args.getString("own") // e.g. "devices/<id>.tend": ours is never read back
      val ownName = own?.substringAfterLast('/')
      val info = src.findFile("sync.json") ?: throw Exception("this isn't a tend sync folder (no sync.json)")
      copyIn(info, File(dir, "sync.json"))
      // Snapshots, and side files: shared AI keys, layouts and the look ("keys/<id>.tend", ...).
      for (sub in listOf("devices", "keys", "layouts", "look")) {
        val local = File(dir, sub)
        local.mkdirs()
        val seen = HashSet<String>()
        src.findFile(sub)?.listFiles()?.forEach { f ->
          val name = f.name ?: return@forEach
          if (!f.isFile || !name.endsWith(".tend") || name == ownName) return@forEach
          seen.add(name)
          val target = File(local, name)
          // Unchanged since the last copy: skip, so a large folder isn't read every minute.
          if (target.exists() && target.length() == f.length() && target.lastModified() == f.lastModified()) {
            return@forEach
          }
          copyIn(f, target)
          target.setLastModified(f.lastModified())
        }
        // Devices removed from the folder are removed here too.
        local.listFiles()?.forEach {
          if (it.name.endsWith(".tend") && it.name != ownName && it.name !in seen) it.delete()
        }
      }
    }
  }

  /**
   * Copy `files` (paths relative to `dir`) to the sync folder, making folders as needed. A file
   * missing from `dir` is deleted from the sync folder. With `create`, the sync folder itself
   * (`sub`) is made if it doesn't exist yet.
   */
  @Command
  fun push(invoke: Invoke) {
    inBackground(invoke) { args ->
      val dest = folder(args.getString("tree"), args.getString("sub"), args.getBoolean("create", false))
      val dir = File(args.getString("dir"))
      val files = args.getJSONArray("files")
      for (i in 0 until files.length()) {
        val rel = files.getString(i)
        val parts = rel.split("/")
        var parent = dest
        for (p in parts.dropLast(1)) {
          parent = parent.findFile(p)?.takeIf { it.isDirectory }
            ?: parent.createDirectory(p)
            ?: throw Exception("can't make the folder $p in the sync folder")
        }
        val name = parts.last()
        val src = File(dir, rel)
        if (!src.exists()) {
          parent.findFile(name)?.delete()
          continue
        }
        val mime = if (name.endsWith(".json")) "application/json" else "application/octet-stream"
        val doc = parent.findFile(name)
          ?: parent.createFile(mime, name)
          ?: throw Exception("can't create $rel in the sync folder")
        if (doc.name != name) {
          doc.delete()
          throw Exception("the sync folder renamed $name to ${doc.name}; it can't be used for tend")
        }
        val out = try {
          activity.contentResolver.openOutputStream(doc.uri, "wt")
        } catch (e: Exception) {
          activity.contentResolver.openOutputStream(doc.uri, "w") // some providers don't offer "wt"
        } ?: throw Exception("can't write $rel in the sync folder")
        out.use { o -> src.inputStream().use { it.copyTo(o) } }
      }
    }
  }

  /** The folder `sub` inside the picked folder `tree` ("" = the picked folder itself). */
  private fun folder(tree: String, sub: String, create: Boolean): DocumentFile {
    val root = DocumentFile.fromTreeUri(activity, Uri.parse(tree))
      ?: throw Exception("the sync folder is no longer available")
    if (!root.exists() || !root.canRead()) {
      throw Exception("tend lost access to the sync folder; turn sync off and on again to choose it")
    }
    if (sub.isEmpty()) return root
    root.findFile(sub)?.takeIf { it.isDirectory }?.let { return it }
    if (!create) throw Exception("the sync folder $sub is missing")
    return root.createDirectory(sub) ?: throw Exception("can't make the folder $sub")
  }

  /** Copy a document to `target`, replacing it only once the copy is complete. */
  private fun copyIn(doc: DocumentFile, target: File) {
    val part = File(target.path + ".part")
    val input = activity.contentResolver.openInputStream(doc.uri) ?: throw Exception("can't read ${doc.name}")
    input.use { i -> part.outputStream().use { i.copyTo(it) } }
    if (!part.renameTo(target)) {
      target.delete()
      if (!part.renameTo(target)) throw Exception("can't save ${target.name}")
    }
  }

  /** File work stays off the main thread; the Rust side waits for the answer. */
  private fun inBackground(invoke: Invoke, work: (JSObject) -> Unit) {
    Thread {
      try {
        work(invoke.getArgs())
        invoke.resolve()
      } catch (e: Exception) {
        invoke.reject(e.message ?: e.toString())
      }
    }.start()
  }
}
