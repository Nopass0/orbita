package dev.orbita.catalog;

import android.app.Activity;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;
import java.util.List;

/** Read only the visible package metadata provided by the system. */
public final class CatalogActivity extends Activity implements View.OnClickListener {
    private TextView heading;
    private TextView label;
    private TextView id;
    private TextView detail;
    private int current;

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
        current++;
        render();
    }

    private void render() {
        PackageManager pm = getPackageManager();
        List<PackageInfo> rows = pm.getInstalledPackages(0);
        int count = rows.size();
        if (current >= count) current = 0;
        PackageInfo value = rows.get(current);
        heading.setText(getString(R.string.position, current + 1, count));
        label.setText(value.applicationInfo.loadLabel(pm));
        id.setText(value.packageName);
        String version = value.versionName;
        if (version == null) version = "—";
        detail.setText(getString(R.string.detail, version, value.versionCode));
    }
}
