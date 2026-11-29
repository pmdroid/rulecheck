locals {
  plain      = "public-read"
  escaped    = "tab\there \"quoted\" é"
  dollar     = "cost: $${amount}"
  percent    = "100%%{x}"
  integer    = 42
  float      = 1.5
  exponent   = 1e3
  negative   = -1
  yes        = true
  nothing    = null
  list       = ["a", 1, false, null, ["nested"]]
  object     = { a = 1, "b" = "two", c : [3] }
  empty_list = []
  empty_map  = {}
  heredoc    = <<EOT
line one
line two
EOT
  indented   = <<-EOT
    kept
      deeper
    EOT
}
