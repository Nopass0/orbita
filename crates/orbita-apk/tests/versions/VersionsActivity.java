package dev.orbita.versions;

import android.app.Activity;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

/** Check the same package by name with and without a visible catalogue. */
public final class VersionsActivity extends Activity implements View.OnClickListener {
    private TextView heading;
    private TextView label;
    private TextView id;
    private TextView detail;
    private int alternate;

    @Override protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        setContentView(R.layout.main);
        heading = (TextView) findViewById(R.id.heading);
        label = (TextView) findViewById(R.id.label);
        id = (TextView) findViewById(R.id.package_id);
        detail = (TextView) findViewById(R.id.detail);
        findViewById(R.id.next).setOnClickListener(this);
        render();
    }

    @Override public void onClick(View button) {
        alternate = 1 - alternate;
        render();
    }

    private PackageInfo query(PackageManager pm, String name) {
        try {
            return pm.getPackageInfo(name, 0);
        } catch (PackageManager.NameNotFoundException missing) {
            return null;
        }
    }

    private ApplicationInfo application(PackageManager pm, String name) {
        try {
            return pm.getApplicationInfo(name, 0);
        } catch (PackageManager.NameNotFoundException missing) {
            return null;
        }
    }

    private void render() {
        PackageManager pm = getPackageManager();
        String name = getApplicationInfo().packageName;
        if (alternate != 0) name = "com.appliberated.helloworldselfaware";
        PackageInfo info = query(pm, name);
        ApplicationInfo app = application(pm, name);
        heading.setText(R.string.position);
        if (info == null || app == null) {
            label.setText(R.string.unavailable);
            id.setText(name);
            detail.setText(R.string.hidden);
            return;
        }
        label.setText(pm.getApplicationLabel(app));
        id.setText(info.packageName);
        detail.setText(getString(R.string.detail, info.versionName, info.versionCode));
    }
}
