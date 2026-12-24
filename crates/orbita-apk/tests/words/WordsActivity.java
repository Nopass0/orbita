package dev.orbita.words;

import android.app.Activity;
import android.os.Bundle;
import android.view.View;
import android.widget.CheckBox;
import android.widget.CompoundButton;
import android.widget.EditText;
import android.widget.Switch;
import android.widget.TextView;

/** A self-contained Android word counter. Press Count to snapshot the current text. */
public final class WordsActivity extends Activity implements View.OnClickListener,
        CompoundButton.OnCheckedChangeListener {
    private CheckBox spaces;
    private Switch show;
    private String analyzed;
    private EditText entry;
    private TextView words;
    private TextView letters;
    private TextView preview;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        setContentView(R.layout.main);
        analyzed = "";
        spaces = (CheckBox) findViewById(R.id.spaces);
        show = (Switch) findViewById(R.id.show);
        spaces.setOnCheckedChangeListener(this);
        show.setOnCheckedChangeListener(this);
        entry = (EditText) findViewById(R.id.entry);
        words = (TextView) findViewById(R.id.words);
        letters = (TextView) findViewById(R.id.letters);
        preview = (TextView) findViewById(R.id.preview);
        findViewById(R.id.count).setOnClickListener(this);
        findViewById(R.id.reset).setOnClickListener(this);
    }

    @Override
    public void onClick(View v) {
        if (v.getId() == R.id.reset) {
            analyzed = "";
            entry.setText("");
            spaces.setChecked(true);
            show.setChecked(true);
        } else {
            analyzed = entry.getText().toString();
        }
        refresh();
    }

    @Override
    public void onCheckedChanged(CompoundButton view, boolean checked) {
        refresh();
    }

    private void refresh() {
        String text = analyzed;
        int n = text.length();
        int count = 0;
        int blanks = 0;
        boolean newWord = true;
        for (int i = 0; i < n; i++) {
            if (Character.isWhitespace(text.charAt(i))) {
                newWord = true;
                blanks++;
            } else if (newWord) {
                count++;
                newWord = false;
            }
        }
        words.setText(Integer.toString(count));
        int length = text.codePointCount(0, n);
        if (!spaces.isChecked()) length -= blanks;
        letters.setText(Integer.toString(length));
        if (text.isEmpty()) {
            preview.setText(R.string.empty);
        } else if (!show.isChecked()) {
            preview.setText(R.string.hidden);
        } else {
            preview.setText(text);
        }
    }
}
