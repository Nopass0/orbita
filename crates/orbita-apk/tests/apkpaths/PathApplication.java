package dev.orbita.apkpaths;

import android.app.Application;
import android.content.Context;
import java.io.File;

/** Resolve only this package's paths after the required super callbacks. */
public final class PathApplication extends Application {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        File source = new File(base.getApplicationInfo().sourceDir);
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("apk", source.getAbsolutePath())
            .putBoolean("readable", source.canRead()).apply();
    }

    @Override public void onCreate() {
        super.onCreate();
        File files = new File(getApplicationInfo().dataDir, "files");
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("directory", files.getPath())
            .putString("root", getFilesDir().getAbsolutePath()).apply();
    }
}
