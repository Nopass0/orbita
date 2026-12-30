package dev.orbita.apkpaths;

import android.app.Application;
import android.content.Context;
import java.io.File;
import java.io.FileInputStream;
import java.io.IOException;

/** Read the signed APK and this installation's own private header. */
public final class PathApplication extends Application {
    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        File source = new File(base.getApplicationInfo().sourceDir);
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("apk", source.getAbsolutePath())
            .putBoolean("readable", source.canRead()).apply();
        final int magic;
        try {
            FileInputStream input = new FileInputStream(source);
            magic = input.read();
            input.close();
        } catch (IOException ignored) {
            return;
        }
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putInt("magic", magic).apply();
    }

    @Override public void onCreate() {
        super.onCreate();
        File files = new File(getApplicationInfo().dataDir, "files");
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putString("directory", files.getPath())
            .putString("root", getFilesDir().getAbsolutePath()).apply();
        final int count;
        byte[] bytes = new byte[4];
        try {
            FileInputStream input = openFileInput("header.bin");
            count = input.read(bytes);
            input.close();
        } catch (IOException ignored) {
            return;
        }
        getSharedPreferences("startup", MODE_PRIVATE).edit()
            .putInt("count", count).putInt("signature", bytes[1]).apply();
    }
}
