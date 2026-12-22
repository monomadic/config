"""Exercise the cleanup menu entry points with disposable storage roots."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


CLEANUP = Path(__file__).resolve().parents[2] / "bin/cleanup"


class StorageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        self.usb = root / "External"
        self.tower = root / "Tower"
        self.models = root / "App/Contents/Resources/models"
        self.research = root / "src/topaz-kit/local"
        scratch = root / "scratch"
        for directory in [self.models, self.usb, self.tower, self.research, scratch]:
            directory.mkdir(parents=True)
        self.env = dict(os.environ, HOME=str(root), CLEANUP_TMP=str(scratch),
                        CLEANUP_SRC=str(root / "src"), TOPAZ_APP=str(root / "App"),
                        CLEANUP_USB=str(self.usb), CLEANUP_TOWER=str(self.tower),
                        CLEANUP_TOWER_UP="1", CLEANUP_PHOTO_MODELS="",
                        CLEANUP_FLOOR_MB="0")  # fixtures are a few bytes
        self.weight = self.models / "ahq-v12-net.tz3"
        self.weight.write_bytes(b"original")

    def cleanup(self, *args):
        return subprocess.check_output([CLEANUP, *args], env=self.env, text=True)

    def move_to_both(self):
        # read -k uses /dev/tty. Drive the same keys as the fzf action.
        script = """
            set timeout 10
            spawn $env(TEST_CLEANUP) --run tmodel ahq-12 -
            expect {
                -exact {[c]ancel} {send m}
                timeout {exit 1}
            }
            expect {
                -exact {[c]ancel} {send b}
                timeout {exit 1}
            }
            expect {
                "press any key" {send x}
                timeout {exit 1}
            }
            expect eof
            exit [lindex [wait] 3]
        """
        return subprocess.run(["expect", "-c", script], env=dict(self.env, TEST_CLEANUP=str(CLEANUP)),
                              capture_output=True, text=True, timeout=20)

    def test_storage_and_two_destination_move(self):
        pack = self.usb / "Models/topaz/decrypted/ahq"
        pack.mkdir(parents=True)
        (pack / "ahq-v12-net.mlmodel").touch()
        (pack / "ahq-v13-net.mlmodel").touch()
        listing = self.cleanup("--list", "storage")
        self.assertIn("weights: Mac · runtime: External/Models", listing)
        self.assertIn("weights: none seen · runtime: External/Models", listing)
        self.assertIn(str(self.weight), self.cleanup("--preview", "model-storage", "ahq-12", "-"))
        result = self.move_to_both()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertFalse(self.weight.exists())
        for drive in [self.usb, self.tower]:
            self.assertEqual((drive / "Backups/topaz-models" / self.weight.name).read_bytes(), b"original")

    def test_conflicting_second_destination_keeps_source(self):
        dest = self.tower / "Backups/topaz-models" / self.weight.name
        dest.parent.mkdir(parents=True)
        dest.write_bytes(b"conflict")
        result = self.move_to_both()
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("Tower verification failed", result.stdout)
        self.assertEqual(self.weight.read_bytes(), b"original")
        self.assertEqual(dest.read_bytes(), b"conflict")
        self.assertEqual((self.usb / "Backups/topaz-models" / self.weight.name).read_bytes(), b"original")

    def test_verify_checks_bytes_and_full_revision_sets(self):
        archive = self.usb / "Backups/topaz-models"
        archive.mkdir(parents=True)
        other = archive / self.weight.name
        helper = CLEANUP.parent / "lib/cleanup-model-storage.py"
        command = ["python3", helper, "verify", "unused", "ahq-12",
                   "--root", "weights", "Mac", self.models, "--root", "weights", "USB", archive]
        other.write_bytes(b"conflict")
        self.assertIn("No identical", subprocess.check_output(command, text=True))
        other.write_bytes(self.weight.read_bytes())
        self.assertIn("Verified identical", subprocess.check_output(command, text=True))
        (archive / "ahq-v12-extra.tz3").touch()
        self.assertIn("No identical", subprocess.check_output(command, text=True))

    def test_research_excludes_tracked_children(self):
        repo = self.research.parent
        subprocess.run(["git", "init", "-q", repo], check=True)
        (self.research / "tracked").touch()
        (self.research / "native capture").mkdir()
        (repo / "notes").write_text("from local/native capture")
        subprocess.run(["git", "-C", repo, "add", "notes", "local/tracked"], check=True)
        listing = self.cleanup("--list", "research")
        self.assertIn("native capture", listing)
        self.assertNotIn("tracked", listing)
        preview = self.cleanup("--preview", "research-item", str(self.research / "native capture"), "-")
        self.assertIn("notes", preview)


if __name__ == "__main__":
    unittest.main()
