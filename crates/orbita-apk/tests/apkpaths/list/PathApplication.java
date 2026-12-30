package dev.orbita.apkpaths;

import android.app.Application;
import android.content.Context;
import java.io.File;

/** Observe this installation's own entries without creating or removing any. */
public final class PathApplication extends Application {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        File source = new File(base.getApplicationInfo().sourceDir);
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("apk", source.getAbsolutePath())
            .putBoolean("readable", source.canRead())
            .putInt("before", base.fileList().length).apply();
    }

    @Override public void onCreate() {
        super.onCreate();
        File data = new File(getApplicationInfo().dataDir);
        File files = getFilesDir();
        File backups = new File(files, "backups");
        File[] roots = data.listFiles();
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("directory", new File(getApplicationInfo().dataDir, "files").getPath())
            .putString("root", files.getAbsolutePath())
            .putBoolean("backups", backups.isDirectory())
            .putInt("entries", files.listFiles().length)
            .putInt("names", files.list().length)
            .putInt("roots", roots.length)
            .putString("first", data.list()[0])
            .putBoolean("directory0", roots[0].isDirectory())
            .putString("root0", roots[0].getName()).apply();
    }
}
