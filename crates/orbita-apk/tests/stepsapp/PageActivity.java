package dev.orbita.stepsapp;

import android.content.Context;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.TextView;
import dev.orbita.reading.BaseActivity;

/** A static label uses the app context. The screen handles all input. */
public final class PageActivity extends BaseActivity implements View.OnClickListener {
    private TextView progress;
    private int pages;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        LinearLayout paper = new LinearLayout(this);
        paper.setOrientation(LinearLayout.VERTICAL);
        Context context = getApplicationContext();
        TextView heading = new TextView(context);
        heading.setText("Pages read today");
        heading.setTextSize(21);
        heading.setGravity(Gravity.CENTER);
        paper.addView(heading);
        progress = new TextView(this);
        progress.setGravity(Gravity.CENTER);
        progress.setTextSize(39);
        progress.setText("0");
        paper.addView(progress);
        Button more = new Button(this);
        more.setText("Finished a page");
        more.setOnClickListener(this);
        paper.addView(more);
        setContentView(paper);
    }

    @Override
    public void onClick(View button) {
        pages++;
        progress.setText(Integer.toString(pages));
    }
}
