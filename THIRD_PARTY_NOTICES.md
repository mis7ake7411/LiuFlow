# Third-party notices

## Traditional-to-simplified character map

`src/core/data/trad2simple.tsv` contains character-pair data generated from the
`_TC_TDATA` and `_TC_CDATA` constants in `UCL_LIU/stts.py`. That file's header
identifies FeatherMountain as its author, dates it 2021-08-08, and labels it
MIT licensed. Its header also says the map is from
[`berniey/hanziconv`'s `charmap.py`](https://github.com/berniey/hanziconv/blob/master/hanziconv/charmap.py).

The hanziconv `charmap.py` header states Copyright 2014 Bernard Yue and Apache
License 2.0. Its README describes the character map as based on the Multi-function
Chinese Character Database developed by the Chinese University of Hong Kong
(CUHK). Those source descriptions are retained here; this notice does not assert
an independent legal review of the underlying database terms.

The TSV is a modified representation of the aligned source arrays: the generator
emits one tab-separated pair per source position and preserves source order.
The Apache License 2.0 text is included in [`licenses/Apache-2.0.txt`](licenses/Apache-2.0.txt).

Sources:

- `UCL_LIU/stts.py`, source header dated 2021-08-08 (local source used to generate the table).
- [hanziconv `charmap.py`](https://github.com/berniey/hanziconv/blob/master/hanziconv/charmap.py).
- [hanziconv README](https://github.com/berniey/hanziconv#license), including its CUHK data-source description.
- [hanziconv LICENSE](https://github.com/berniey/hanziconv/blob/master/LICENSE).

The UCL source header supplies an MIT license label and author attribution but
does not include a separate copyright line or the full MIT permission text. The
following is the standard MIT permission notice associated with that label:

> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all
> copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.
