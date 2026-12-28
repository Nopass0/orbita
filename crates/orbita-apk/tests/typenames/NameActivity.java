package dev.orbita.typenames;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.TextView;

public final class NameActivity extends Activity {
    private TextView title;

    @Override protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        title = (TextView) findViewById(R.id.title);
        showActivity(null);
    }

    public void showActivity(View button) {
        Class<?> type = getClass();
        title.setText(type == NameActivity.class ? type.getName() : "Wrong Activity");
    }

    public void showApplication(View button) {
        Class<?> type = getApplicationContext().getClass();
        title.setText(type == NameApplication.class ? type.getName() : "Wrong Application");
    }

    public void showString(View button) {
        Class<?> type = getPackageName().getClass();
        title.setText(type == String.class ? type.getName() : "Wrong String");
    }
}
