(vl-load-com)

(defun hb:field (value / result item)
  (cond
    ((null value) "")
    ((listp value)
      (setq result "")
      (foreach item value
        (setq result (strcat result (if (= result "") "" "|") (hb:field item))))
      result)
    ((= (type value) 'STR) (vl-string-translate "|" "/" value))
    ((= (type value) 'REAL) (rtos value 2 12))
    (T (vl-princ-to-string value))))

(defun hb:bounds (entity / lo hi obj)
  (setq obj (vlax-ename->vla-object entity))
  (vla-getboundingbox obj 'lo 'hi)
  (append (vlax-safearray->list lo) (vlax-safearray->list hi)))

(defun hb:door-leaves (name / block entity info advance centres centre)
  (setq block (if name (tblobjname "BLOCK" name))
        entity (if block (entnext block))
        advance T)
  (while (and entity advance)
    (setq info (entget entity))
    (cond
      ((= (cdr (assoc 0 info)) "ENDBLK") (setq advance nil))
      ((= (cdr (assoc 0 info)) "ARC")
        (setq centre (cdr (assoc 10 info)))
        (if (not (vl-some '(lambda (p) (equal p centre 0.0001)) centres))
          (setq centres (cons centre centres)))))
    (if advance (setq entity (entnext entity))))
  (if (member (length centres) '(1 2)) (length centres)))

(defun hb:row (entity / data kind base extent extra pt item)
  (setq data (entget entity)
        kind (cdr (assoc 0 data))
        base (list kind (cdr (assoc 5 data)) (cdr (assoc 8 data)))
        extent (vl-catch-all-apply 'hb:bounds (list entity)))
  (if (vl-catch-all-error-p extent) (setq extent '(0 0 0 0 0 0)))
  (setq extra
    (cond
      ((= kind "TCH_WALL")
        (append
          (vlax-curve-getStartPoint entity)
          (vlax-curve-getEndPoint entity)
          (list (cdr (assoc 50 data)))))
      ((= kind "TCH_OPENING")
        (list (cdr (assoc 71 data)) (cdr (assoc 1 data)) (cdr (assoc 302 data))
          (if (= (cdr (assoc 71 data)) 0) (hb:door-leaves (cdr (assoc 1 data))))))
      ((= kind "LINE") (append (cdr (assoc 10 data)) (cdr (assoc 11 data))))
      ((= kind "TCH_SLAB")
        (append
          (list (cdr (assoc 148 data)) (cdr (assoc 149 data)))
          (apply 'append
            (mapcar 'cdr (vl-remove-if-not '(lambda (pair) (= (car pair) 10)) data)))))
      ((member kind '("TEXT" "MTEXT" "TCH_TEXT" "TCH_MTEXT"))
        (append (list (cdr (assoc 1 data)) (cdr (assoc 302 data))) (cdr (assoc 10 data))))
      (T nil)))
  ; Keep empty fields for missing values such as a door without a tag.
  (setq pt (hb:field (append base extent)))
  (foreach item extra (setq pt (strcat pt "|" (hb:field item))))
  pt)

(defun hb:blocks (/ record origin entity info kind group groups name select)
  (setq record (tblnext "BLOCK" T))
  (while record
    (setq name (cdr (assoc 2 record)))
    (if (not (wcmatch name "`**"))
      (progn
        (setq origin (tblobjname "BLOCK" name)
              entity (entnext origin)
              group nil
              select nil)
        (while entity
          (setq info (entget entity) kind (cdr (assoc 0 info)))
          (cond
            ((= kind "ENDBLK") (setq entity nil))
            (T
              (if (member kind '("TCH_WALL" "TCH_OPENING" "TCH_COLUMN" "TCH_AXIS_LABEL"))
                (setq select T))
              (if (member kind '("TCH_WALL" "TCH_OPENING" "TCH_RECTSTAIR" "TCH_LINESTAIR" "TCH_COLUMN" "TCH_AXIS_LABEL" "TCH_SLAB" "TCH_TEXT" "TCH_MTEXT" "LINE" "TEXT" "MTEXT" "INSERT"))
                (setq group (cons entity group)))
              (setq entity (entnext entity)))))
        (if select (setq groups (cons (cons name (reverse group)) groups)))))
    (setq record (tblnext "BLOCK")))
  (reverse groups))

(defun hb:survey (file include-blocks / output set index entity row olddim box groups group openings)
  (setq output (open file "w")
        olddim (getvar "DIMZIN"))
  (setvar "DIMZIN" 0)
  (write-line "HABITAT-TCH-1" output)
  (setq set (ssget "_X" '((410 . "Model")
    (0 . "TCH_WALL,TCH_OPENING,TCH_RECTSTAIR,TCH_LINESTAIR,TCH_COLUMN,TCH_AXIS_LABEL,TCH_SLAB,TCH_TEXT,TCH_MTEXT,LINE,TEXT,MTEXT,INSERT"))))
  (setq index 0)
  (if set
    (repeat (sslength set)
      (setq groups (cons (ssname set index) groups)
            index (1+ index))))
  (setq groups (cons (cons "Model" (reverse groups)) (if include-blocks (hb:blocks))))
  (foreach group groups
    (write-line (strcat "BLOCK|" (car group)) output)
    (foreach entity (cdr group)
      (setq row (vl-catch-all-apply 'hb:row (list entity)))
      (if (vl-catch-all-error-p row)
        (write-line (strcat "ERROR|" (cdr (assoc 5 (entget entity)))) output)
        (progn
          (write-line row output)
          (if (wcmatch row "TCH_OPENING|*") (setq openings (cons entity openings)))))))
  (command "_.VPOINT" "1,-1,1")
  (command "_.REGEN")
  (write-line "MEASUREMENTS" output)
  (foreach entity openings
      (setq box (vl-catch-all-apply 'hb:bounds (list entity)))
      (if (not (vl-catch-all-error-p box))
        (write-line (hb:field (append (list "OPENING_3D" (cdr (assoc 5 (entget entity)))) box)) output)))
  (setvar "DIMZIN" olddim)
  (write-line "END" output)
  (close output)
  (princ))
