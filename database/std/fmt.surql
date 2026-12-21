DEFINE FUNCTION OVERWRITE fn::distime::fmt::user($id: string) -> string    { RETURN "<@" + $id + ">"; };
DEFINE FUNCTION OVERWRITE fn::distime::fmt::role($id: string) -> string    { RETURN "<@&" + $id + ">"; };
DEFINE FUNCTION OVERWRITE fn::distime::fmt::channel($id: string) -> string { RETURN "<#" + $id + ">"; };

DEFINE FUNCTION OVERWRITE fn::distime::fmt::time($at: datetime, $style: option<string>) -> string {
    RETURN "<t:" + <string>time::unix($at) + ":" + ($style ?? "f") + ">";
} COMMENT "Discord relative/absolute timestamp. Styles: t T d D f F R.";

DEFINE FUNCTION OVERWRITE fn::distime::fmt::escape($text: string) -> string {
    LET $s = string::replace($text, "\\", "\\\\");
    LET $s = string::replace($s, "*", "\\*");
    LET $s = string::replace($s, "_", "\\_");
    LET $s = string::replace($s, "~", "\\~");
    LET $s = string::replace($s, "`", "\\`");
    LET $s = string::replace($s, "|", "\\|");
    RETURN string::replace($s, ">", "\\>");
} COMMENT "Escape user-controlled text before interpolating it into a view.";

DEFINE FUNCTION OVERWRITE fn::distime::fmt::code($text: string, $lang: option<string>) -> string {
    RETURN "```" + ($lang ?? "") + "\n" + string::replace($text, "```", "``\u{200b}`") + "\n```";
};

DEFINE FUNCTION OVERWRITE fn::distime::fmt::truncate($text: string, $max: int) -> string {
    IF string::len($text) <= $max { RETURN $text; };
    RETURN string::slice($text, 0, $max - 1) + "…";
};
