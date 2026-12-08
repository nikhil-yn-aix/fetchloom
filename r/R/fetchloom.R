# each helper runs `fetchloom --json --progress` and returns a path, or stops with a fetchloom_error
# holding the error fetchloom gave. warnings become R warnings, and progress lines reach the console as they come.

path <- function(name, project = ".", yes = FALSE, offline = FALSE, locked = FALSE) {
  name <- one_string(name, "name")
  arguments <- c("path", switches(yes = yes, offline = offline, locked = locked), "--", name)
  call <- function(names) {
    if (length(names) != 1L) {
      return(NULL)
    }
    switched <- r_switches(yes = yes, offline = offline, locked = locked)
    r_call("path", c(r_string(names), given_project(project), switched))
  }
  run(arguments, project, call)$path
}

sync <- function(project = ".", names = character(), yes = FALSE, offline = FALSE,
                 strict = FALSE, locked = FALSE, verify = FALSE) {
  arguments <- c(
    "sync",
    switches(yes = yes, offline = offline, locked = locked, verify = verify, strict = strict)
  )
  names <- as.character(names)
  if (length(names) > 0L) {
    arguments <- c(arguments, "--", names)
  }
  call <- function(names) {
    named <- if (length(names) == 1L) {
      r_string(names)
    } else {
      paste0("c(", paste(r_string(names), collapse = ", "), ")")
    }
    switched <- r_switches(
      yes = yes, offline = offline, strict = strict, locked = locked, verify = verify
    )
    r_call("sync", c(given_project(project), paste0("names = ", named), switched))
  }
  run(arguments, project, call)$project
}

download <- function(link, path = NULL, folder = NULL, sha256 = NULL, decompress = FALSE,
                     force = FALSE, yes = FALSE, offline = FALSE) {
  link <- one_string(link, "link")
  if (!is.null(path) && !is.null(folder)) {
    stop(fetchloom_error(
      "usage",
      "download writes one file at path or fills a folder, so it takes path or folder, not both"
    ))
  }
  if (isTRUE(force) && is.null(path)) {
    stop(fetchloom_error("usage", "force = TRUE replaces only the file at path, so it needs path"))
  }
  arguments <- "get"
  if (!is.null(path)) {
    arguments <- c(arguments, paste0("--output=", local_path(path)))
  }
  if (!is.null(folder)) {
    arguments <- c(arguments, paste0("--dir=", local_path(folder)))
  }
  if (!is.null(sha256)) {
    arguments <- c(arguments, paste0("--sha256=", one_string(sha256, "sha256")))
  }
  arguments <- c(
    arguments,
    switches(decompress = decompress, force = force, yes = yes, offline = offline),
    "--", link
  )
  result <- run(arguments, ".")
  if (is.null(path)) result$folder else result$file
}

# `call` turns the dataset names in a command fetchloom suggests into the R call that does the same
run <- function(arguments, project, call = NULL) {
  program <- program()
  words <- c("--json", "--progress", paste0("-C=", local_path(project)), arguments)
  said <- suppressWarnings(system2(
    program, command_words(words),
    stdout = TRUE, stderr = "", stdin = nullfile()
  ))
  code <- attr(said, "status")
  code <- if (is.null(code)) 0L else as.integer(code)
  said <- as.character(said)
  Encoding(said) <- "UTF-8"
  answer <- tryCatch(
    parse_json(paste(said, collapse = "\n"), simplifyVector = FALSE),
    error = function(error) NULL
  )
  if (!is.list(answer) || is.null(answer$status)) {
    stop(fetchloom_error(
      NA_character_,
      sprintf("fetchloom exited with code %d without a JSON answer", code),
      code = code
    ))
  }
  for (warned in answer$warnings) {
    told <- shown(c(warned$message, unlist(warned$details), warned$help))
    warning(fetchloom_warning(warned$kind, paste(told, collapse = "; ")))
  }
  if (!identical(answer$status, "ok")) {
    failed <- answer$errors[[1]]
    help <- if (is.null(failed$help)) NULL else as_calls(shown(failed$help), arguments[[1]], project, call)
    stop(fetchloom_error(
      failed$kind, shown(failed$message), shown(unlist(failed$details)), help, code, answer$result
    ))
  }
  answer$result
}

# the fetchloom program in the first absolute folder of PATH that holds it, else where the installers put it.
# on windows only fetchloom.exe counts: a .cmd or .bat runs through cmd.exe, which would read a link as commands
program <- function() {
  windows <- .Platform$OS.type == "windows"
  name <- if (windows) "fetchloom.exe" else "fetchloom"
  folders <- strsplit(Sys.getenv("PATH"), .Platform$path.sep, fixed = TRUE)[[1]]
  home <- Sys.getenv(if (windows) "LOCALAPPDATA" else "HOME")
  if (nzchar(home)) {
    installed <- if (windows) {
      file.path(home, "Programs", "fetchloom", "bin")
    } else {
      file.path(home, ".local", "bin")
    }
    folders <- c(folders, installed)
  }
  for (folder in folders) {
    candidate <- file.path(folder, name)
    if (absolute(folder, windows) && file.exists(candidate) && !dir.exists(candidate) &&
      file.access(candidate, 1L) == 0L) {
      return(candidate)
    }
  }
  stop(
    "the fetchloom program is missing: install it as ",
    "https://github.com/nikhil-yn-aix/fetchloom#install says, or put it on PATH",
    call. = FALSE
  )
}

# a relative folder, an empty entry among them, depends on the working folder, where a cloned
# project could hold a program of that name
absolute <- function(folder, windows) {
  if (windows) {
    grepl("^([A-Za-z]:[\\\\/]|[\\\\/]{2})", folder)
  } else {
    startsWith(folder, "/")
  }
}

# system2 pastes its arguments into one command line: sh reads it on unix, and on windows the
# program splits it by the c runtime's rules
command_words <- function(words, windows = .Platform$OS.type == "windows") {
  if (windows) {
    vapply(words, windows_word, character(1), USE.NAMES = FALSE)
  } else {
    shQuote(words, type = "sh")
  }
}

windows_word <- function(word) {
  if (nzchar(word) && !grepl("[[:space:]\"]", word)) {
    return(word)
  }
  quoted <- ""
  backslashes <- 0L
  for (letter in strsplit(word, "", fixed = TRUE)[[1]]) {
    if (letter == "\\") {
      backslashes <- backslashes + 1L
      next
    }
    if (letter == "\"") {
      quoted <- paste0(quoted, strrep("\\", 2L * backslashes + 1L), "\"")
    } else {
      quoted <- paste0(quoted, strrep("\\", backslashes), letter)
    }
    backslashes <- 0L
  }
  paste0("\"", quoted, strrep("\\", 2L * backslashes), "\"")
}

# fetchloom's text as a person reads it at a terminal: suggested commands lose the flags this package adds, and control
# and bidi characters become escapes as in the cli, so a name from a server cannot recolor the console or reorder its words.
shown <- function(text) {
  escaped(gsub("`fetchloom --json --progress ", "`fetchloom ", as.character(text), fixed = TRUE))
}

# fetchloom suggests a fix by retyping the command the helper ran, as `fetchloom -C=. path -- iris`,
# or by an example such as `fetchloom path iris`. each with plain names becomes the R call `call`
# makes from them; a name or folder a shell needs quoted stays as fetchloom wrote it.
as_calls <- function(text, command, project, call) {
  given <- given_word(project)
  if (is.null(call) || is.null(given)) {
    return(text)
  }
  plain <- "[A-Za-z0-9_./:@%+=,~-]+"
  pattern <- paste0(
    "`fetchloom (?:\\Q", given, "\\E )?", command,
    "(?: --[a-z-]+)*(?: --)?((?: ", plain, ")+)`"
  )
  found <- gregexpr(pattern, text, perl = TRUE)
  regmatches(text, found) <- lapply(regmatches(text, found), function(commands) {
    vapply(commands, function(suggested) {
      named <- trimws(sub(pattern, "\\1", suggested, perl = TRUE))
      names <- strsplit(named, " ", fixed = TRUE)[[1]]
      made <- call(names)
      if (is.null(made)) suggested else paste0("`", made, "`")
    }, character(1), USE.NAMES = FALSE)
  })
  text
}

# the -C word the helper gives fetchloom for `project`, as fetchloom retypes it, or NULL for a folder
# it quotes. a plain word is quoted anyway where it holds ~ after its =, and on windows where
# powershell would split it, as at a dash and a dot
given_word <- function(project, windows = .Platform$OS.type == "windows") {
  word <- paste0("-C=", local_path(project))
  safe <- if (windows) "^[A-Za-z0-9_./:@%+=~-]+$" else "^[A-Za-z0-9_./:@%+=~,-]+$"
  if (!grepl(safe, word) || grepl("~", substring(word, 4L), fixed = TRUE)) {
    return(NULL)
  }
  if (windows && grepl(".", word, fixed = TRUE)) {
    return(paste0("\"", word, "\""))
  }
  word
}

r_string <- function(text) {
  encodeString(as.character(text), quote = "\"")
}

r_call <- function(helper, words) {
  paste0("fetchloom::", helper, "(", paste(words, collapse = ", "), ")")
}

given_project <- function(project) {
  if (identical(project, ".")) character() else paste0("project = ", r_string(project))
}

r_switches <- function(...) {
  wanted <- list(...)
  on <- vapply(wanted, isTRUE, logical(1))
  sprintf("%s = TRUE", names(wanted)[on])
}

escaped <- function(text) {
  vapply(as.character(text), escaped_one, character(1), USE.NAMES = FALSE)
}

escaped_one <- function(text) {
  if (is.na(text)) {
    return(text)
  }
  points <- utf8ToInt(enc2utf8(text))
  if (anyNA(points)) {
    return(text)
  }
  # the c0 and c1 controls, the arabic letter mark, the left-to-right and right-to-left marks, and
  # the bidi embeddings, overrides and isolates
  control <- points < 32L | (points >= 127L & points <= 159L) |
    points %in% c(0x61cL, 0x200eL, 0x200fL) |
    (points >= 0x202aL & points <= 0x202eL) | (points >= 0x2066L & points <= 0x2069L)
  if (!any(control)) {
    return(text)
  }
  parts <- vapply(seq_along(points), function(at) {
    point <- points[[at]]
    if (!control[[at]]) {
      return(intToUtf8(point))
    }
    switch(as.character(point),
      "9" = "\\t",
      "10" = "\\n",
      "13" = "\\r",
      sprintf("\\u{%x}", point)
    )
  }, character(1))
  paste(parts, collapse = "")
}

one_string <- function(value, what) {
  if (!is.character(value) || length(value) != 1L || is.na(value)) {
    stop(fetchloom_error("usage", paste0(what, " must be one string")))
  }
  value
}

local_path <- function(path) {
  path.expand(one_string(as.character(path), "a path"))
}

switches <- function(...) {
  wanted <- list(...)
  on <- vapply(wanted, isTRUE, logical(1))
  sprintf("--%s", names(wanted)[on])
}

fetchloom_error <- function(kind, message, details = character(), help = NULL,
                            code = NA_integer_, result = NULL) {
  structure(
    class = c("fetchloom_error", "error", "condition"),
    list(
      message = message, call = NULL, kind = kind, details = details, help = help,
      code = code, result = result
    )
  )
}

fetchloom_warning <- function(kind, message) {
  structure(
    class = c("fetchloom_warning", "warning", "condition"),
    list(message = message, call = NULL, kind = kind)
  )
}

# reads like the command line's error: the message, then each detail and the help on a line of
# its own
conditionMessage.fetchloom_error <- function(c) {
  error <- c
  first <- if (is.na(error$kind)) error$message else paste0(error$kind, ": ", error$message)
  lines <- c(first, if (length(error$details) > 0L) paste0("  ", error$details))
  if (!is.null(error$help)) {
    lines <- c(lines, paste0("  help: ", error$help))
  }
  paste(lines, collapse = "\n")
}
