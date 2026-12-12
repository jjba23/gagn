;; gagn -- floating desktop widgets written in Rust, GTK4 and GNU Guile Scheme
;;
;; SPDX-License-Identifier: MIT
;; Copyright © Josep Bigorra <jjbigorra@gmail.com>

;;; Commentary:
;;
;; The cards' own settings language.
;;
;; A card program reads its own configuration; it does not ask a shell to
;; evaluate one for it.  A settings file is Scheme that imports this module and
;; says what the cards are:
;;
;;   (use-modules (gagn config))
;;
;;   (gagn!
;;    #:skin (skin #:background "#181b22" #:radius 12)
;;    #:widgets (list (weather #:x 40 #:y 64 #:width 340 #:height 220
;;                             #:monitor "default"
;;                             #:size 'medium #:anchor 'top-left)))
;;
;; Every constructor returns the plain alist the Rust side decodes, so this
;; module is the whole contract: no field is added in Rust that a settings file
;; cannot name, and an option this page does not know still reaches the card
;; that owns it.
;;
;; A card row has the same shape `shell-widgets->alists' in whelk's
;; `(whelk state)' produces, so a snapshot written by a shell and one read here
;; decode into the same types.  The placement keys are written with the same
;; defaults `gagn::WidgetConfig::from_alist' carries, and a card that names no
;; pixels omits `width' and `height' so that the Rust side gives it its kind's
;; standard size -- or the size its family scales to -- from the one table that
;; knows them.
;;
;; The skin is the cards' material, the same `Skin' the shell's first bar used
;; to describe: a palette key, the corner radius, the glass.  Its defaults are
;; the ones `gagn::Skin::default' has, so `(skin)' and no skin at all draw
;; the same card.

;;; Code:

(define-module (gagn config)
  ;; `system' is the desktop card that reads the machine, and a settings file
  ;; that imports this module shadows Guile's own `system' procedure with it.
  ;; Saying so is what keeps every import of this module quiet; a file that
  ;; wants to run a command can still reach the core binding with
  ;; `((@ (guile) system) "date")'.
  #:replace (system)
  #:export (gagn!
            gagn-snapshot->alist
            reset-gagn!
            skin
            frost
            card
            clock calendar weather battery notes reminders world-clock stocks
            currency now-playing visualizer media photos files news system
            cpu-meter custom pomodoro actions disk picture-puzzle))

;; ---------------------------------------------------------------------------
;; Keywords and alists
;; ---------------------------------------------------------------------------

(define (key->symbol key)
  "Return KEY, a keyword, symbol or string, as a symbol."
  (cond ((keyword? key) (keyword->symbol key))
        ((symbol? key) key)
        ((string? key) (string->symbol key))
        (else (string->symbol (simple-format #f "~a" key)))))

(define (name->symbol value)
  "Return VALUE, a symbol, string or keyword, as a symbol.

A card's kind, size family and anchor travel as symbols, which is what
`gagn::WidgetConfig::from_alist' reads; a word a settings file wrote as a
string is the same word."
  (key->symbol value))

;; The keyword arguments a caller passed as a flat list become the alist the
;; card options use: `#:format "%H:%M"' is `((format . "%H:%M"))'.  A keyword
;; with no value is dropped rather than paired with nothing.
(define (options->alist options)
  (let loop ((rest options) (acc '()))
    (cond ((null? rest) (reverse acc))
          ((null? (cdr rest)) (reverse acc))
          (else
           (loop (cddr rest)
                 (cons (cons (key->symbol (car rest)) (cadr rest)) acc))))))

(define (option-ref options key default)
  "Return the value of KEY in the flat keyword list OPTIONS, or DEFAULT."
  (let loop ((rest options))
    (cond ((null? rest) default)
          ((null? (cdr rest)) default)
          ((eq? (car rest) key) (cadr rest))
          (else (loop (cddr rest))))))

(define (options-remove options keys)
  "Return OPTIONS without the keyword pairs whose key is in KEYS."
  (let loop ((rest options) (acc '()))
    (cond ((null? rest) (reverse acc))
          ((null? (cdr rest)) (reverse acc))
          ((memq (car rest) keys) (loop (cddr rest) acc))
          (else (loop (cddr rest) (cons (cadr rest) (cons (car rest) acc)))))))

;; ---------------------------------------------------------------------------
;; The skin
;; ---------------------------------------------------------------------------

(define* (frost #:key
                (enabled #f)
                (tint "")
                (opacity 0.62)
                (warmth 0.35)
                (grain 0.06)
                (highlight 0.30)
                (shadow 0.35)
                #:allow-other-keys)
  "Describe the frosted-glass finish a card is drawn with.

ENABLED turns it on, TINT is the colour laid over the card's own background,
and OPACITY, WARMTH, GRAIN, HIGHLIGHT and SHADOW are the finish's strengths,
each between 0 and 1.  The defaults are the ones `gagn::Frost::default'
holds."
  (list (cons 'enabled (if enabled #t #f))
        (cons 'tint tint)
        (cons 'opacity opacity)
        (cons 'warmth warmth)
        (cons 'grain grain)
        (cons 'highlight highlight)
        (cons 'shadow shadow)))

(define (default-frost)
  "Return the finish a card nobody frosted is drawn with."
  (frost))

(define* (skin #:key
               (foreground #f)
               (background "#161a24")
               (accent "#7aa2f7")
               (border-color "rgba(255, 255, 255, 0.09)")
               (radius 20)
               (opacity 0.92)
               (blur 20)
               (shine 0.30)
               (reflection 0.10)
               (flare 0.40)
               (font #f)
               (font-size #f)
               (frost (default-frost))
               #:allow-other-keys)
  "Describe the material every card is drawn with.

FOREGROUND, BACKGROUND, ACCENT and BORDER-COLOR are CSS colours; `#f' means
the card names no such colour, which is not the same thing as naming one; with
no foreground the card uses light ink on a dark pane and dark ink on a light
one.  RADIUS is in pixels, OPACITY, SHINE, REFLECTION and FLARE are between 0
and 1, BLUR is the softness of the card's shadow in pixels, and FONT and
FONT-SIZE are CSS font descriptions.  FROST is a `(frost ...)' record.

Every default here is the value `gagn::Skin::default' holds, so a settings
file that names one key changes one thing."
  (list (cons 'foreground foreground)
        (cons 'background background)
        (cons 'accent accent)
        ;; The two colours the Rust decoder spells with an underscore keep the
        ;; shell's key names, so there is one spelling on the wire and two in
        ;; Scheme only because a keyword with a dash reads better.
        (cons 'border_color border-color)
        (cons 'radius radius)
        (cons 'opacity opacity)
        (cons 'blur blur)
        (cons 'shine shine)
        (cons 'reflection reflection)
        (cons 'flare flare)
        (cons 'font font)
        (cons 'font_size font-size)
        (cons 'frost frost)))

;; ---------------------------------------------------------------------------
;; The cards
;; ---------------------------------------------------------------------------

;; The keys that are the card's placement rather than its kind's options.  A
;; card names them itself; everything else it is given belongs to its kind and
;; travels in the `options' alist.
(define %placement-keys
  '(#:x #:y #:width #:height #:monitor #:size #:anchor #:options))

(define* (card kind #:rest options)
  "Describe one floating card of KIND.

Every kind is in the catalogue `src/catalogue.rs' describes, and
`gagn --describe-widget KIND' prints the same table for one of them.

KIND is one of 'clock, 'calendar, 'weather, 'battery, 'notes, 'reminders,
'world-clock, 'stocks, 'currency, 'now-playing, 'visualizer, 'media, 'photos,
'files, 'news, 'system, 'cpu-meter, 'custom, 'pomodoro, 'actions, 'disk or
'picture-puzzle, or a kind a later gagn adds.  X and Y are the
card's distance from ANCHOR's edges on MONITOR (\"default\" or a connector such
as \"DP-1\").  ANCHOR is where the card is pinned -- 'top-left (the default),
'top, 'top-right, 'left, 'center, 'right, 'bottom-left, 'bottom or
'bottom-right -- so a card in a corner keeps that corner on a differently sized
screen.  SIZE is 'small, 'medium or 'large and scales the kind's standard size;
WIDTH and HEIGHT, when given, win over it.

Every other keyword is the card kind's own option and is collected into the
`options' alist: the weather takes `#:latitude', `#:longitude' and
`#:forecast-days', Notes takes `#:text' or `#:file', Reminders takes `#:items',
and every card accepts `#:id', `#:title', `#:css', `#:tooltip', `#:interval' and
the mouse actions `#:on-click', `#:on-click-middle', `#:on-click-right',
`#:on-scroll-up' and `#:on-scroll-down'.  `#:options' itself takes an alist,
which is how a file names a key this module has no keyword for; it wins over
the flat keywords.

ID is the card's stable name.  Its saved position and its own visibility are
keyed by it, so a card that comes and goes does not carry another card's state
with it.  Letters, digits, `-' and `_' are kept, anything else becomes a dash,
and no two cards may share one; `gagn --check' reports a repeat, and
`gagn --widgets' prints the ids the running cards ended up with."
  (let* ((named (option-ref options #:options '()))
         (flat (options-remove options %placement-keys))
         (width (option-ref options #:width #f))
         (height (option-ref options #:height #f)))
    (append
     (list (cons 'kind (name->symbol kind))
           (cons 'x (option-ref options #:x 48))
           (cons 'y (option-ref options #:y 64)))
         ;; A card that named a size keeps its family; one that named pixels keeps
         ;; the pixels, and the size its kind would take fills the other direction.
         ;; A card that named neither width nor height leaves both out, so the
         ;; kind's standard size -- or the size its family scales to -- is decided
         ;; where the size table is.
     (if width (list (cons 'width width)) '())
     (if height (list (cons 'height height)) '())
     (list (cons 'monitor (let ((monitor (option-ref options #:monitor "default")))
                            (cond ((symbol? monitor) (symbol->string monitor))
                                  ((string? monitor) monitor)
                                  (else "default"))))
           (cons 'size (name->symbol (option-ref options #:size 'medium)))
           (cons 'anchor (name->symbol (option-ref options #:anchor 'top-left)))
           (cons 'options (append (options->alist flat)
                                  (if (list? named) named '())))))))

(define-syntax-rule (define-kind name kind)
  (define* (name #:rest options) (apply card kind options)))

;; The kinds this program draws.  A kind with no constructor here is still
;; reachable through `(card 'kind #:option value ...)'; the list grows with the
;; factory table in `src/widgets.rs', not with this file's imagination.
(define-kind clock 'clock)
(define-kind calendar 'calendar)
(define-kind weather 'weather)
(define-kind battery 'battery)
(define-kind notes 'notes)
(define-kind reminders 'reminders)
(define-kind world-clock 'world-clock)
(define-kind stocks 'stocks)
(define-kind currency 'currency)
(define-kind now-playing 'now-playing)
(define-kind visualizer 'visualizer)
(define-kind media 'media)
(define-kind photos 'photos)
(define-kind files 'files)
(define-kind news 'news)
(define-kind system 'system)
(define-kind cpu-meter 'cpu-meter)
(define-kind custom 'custom)
(define-kind pomodoro 'pomodoro)
(define-kind actions 'actions)
(define-kind disk 'disk)
(define-kind picture-puzzle 'picture-puzzle)

;; ---------------------------------------------------------------------------
;; The entry point
;; ---------------------------------------------------------------------------

;; What this configuration asked for.  `#f' until `gagn!' is called, so a
;; file that says nothing gets the built-in desktop rather than the previous
;; file's, which is what a second read in one process would otherwise return.
(define *skin* #f)
(define *widgets* #f)

(define* (gagn! #:key (skin #f) (widgets '()) #:allow-other-keys)
  "Say what this desktop is: its SKIN and its WIDGETS.

WIDGETS is a list of `(clock ...)', `(weather ...)' and their siblings.  SKIN
is a `(skin ...)' record; left out, the built-in material is used."
  (set! *skin* skin)
  (set! *widgets* (if (list? widgets) widgets '()))
  (gagn-snapshot->alist))

(define (gagn-snapshot->alist)
  "Return the configured desktop as the alist the Rust reader decodes.

This is the one answer the program asks for: a skin and the card rows."
  (list (cons 'skin (or *skin* (skin)))
        (cons 'widgets (or *widgets* '()))))

(define (reset-gagn!)
  "Forget every `gagn!' call and return the built-in desktop.

The reader calls this before it evaluates a settings file, so a file that sets
only some of what a previous one set cannot inherit the rest."
  (set! *skin* #f)
  (set! *widgets* #f)
  (gagn-snapshot->alist))
