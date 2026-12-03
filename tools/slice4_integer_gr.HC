// Slice 4 (Option 1): self-contained, integer-only, no-trig HolyC.
// NOT a Terry file. Uses only the holyc2rust subset. Host `gr_plot`/`gr_line`
// calls are emitted by name; kernel adaptation is separate (not claimed).
I64 RectBorder(I64 x, I64 y, I64 w, I64 h, I64 c) {
    gr_line(x, y, x + w, y, c);
    gr_line(x + w, y, x + w, y + h, c);
    gr_line(x + w, y + h, x, y + h, c);
    gr_line(x, y + h, x, y, c);
    return w * h;
}

I64 PlotCorners(I64 x, I64 y, I64 w, I64 h, I64 c) {
    gr_plot(x, y, c);
    gr_plot(x + w, y, c);
    gr_plot(x + w, y + h, c);
    gr_plot(x, y + h, c);
    return 4;
}
