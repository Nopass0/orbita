package dev.orbita.reading;

/** An intermediate Activity with state but no onCreate override. */
public abstract class SectionActivity extends TitleActivity {
    protected int pages;

    protected SectionActivity() {
        pages = 0;
    }
}
