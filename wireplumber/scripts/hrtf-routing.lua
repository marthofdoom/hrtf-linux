-- WirePlumber 0.5 routing script (M3, D-040): per-stream routing to the hrtf-linux node.
--
-- Rules come from `[routing]` in hrtf.toml (one source of truth), rendered to a WirePlumber config
-- snippet by `hrtfctl routing print`:
--   default = "bypass"                        # profile of streams no rule matches
--   [[routing.rule]]
--   match = { "media.role" = "Game" }         # WirePlumber match syntax; ALL keys must match
--   profile = "spatial"                       # spatial | bypass
-- Values use WirePlumber's rule syntax: exact string, "~regex", "!negated". The LAST matching rule wins.
--
-- spatial: a hook on `select-target` (before linking/find-defined-target) picks the hrtf sink as the
--          stream's target. bypass / no match / node absent / user-chosen target: nothing is done,
--          the normal policy links the stream (default sink). Nothing is ever moved or unlinked here.
-- Loop guard: only Stream/Output/Audio nodes are considered; the node's own playback stream
--          (`<sink>.output`) and anything sharing the sink's node.link-group are never routed to it.
-- Rules are read once at startup: after editing hrtf.toml regenerate the snippet and restart wireplumber.
--
-- SPDX-License-Identifier: MIT

lutils = require ("linking-utils")
cutils = require ("common-utils")
log = Log.open_topic ("s-hrtf-routing")

-- Config section `hrtf.routing` / `hrtf.routing.rules`, rendered from hrtf.toml by `hrtfctl routing print`
-- (WirePlumber's Lua sandbox has no file access). Rules are already in WirePlumber match/actions form.
local cfg = Conf.get_section_as_json ("hrtf.routing", Json.Object {}):parse ()
local json_rules = Conf.get_section_as_json ("hrtf.routing.rules", Json.Array {})
cfg.sink = cfg.sink or "hrtf.sink"
cfg.default = cfg.default or "bypass"
if cfg.default ~= "spatial" and cfg.default ~= "bypass" then
  -- Documented degrade: no routing, every stream keeps the normal policy. Never silent.
  log:warning ("hrtf-routing disabled: hrtf.routing default must be spatial|bypass, got " .. tostring (cfg.default))
  return
end

local function profile_of (props)
  local p = JsonUtils.match_rules_update_properties (json_rules, props)
  return p ["hrtf.profile"] or cfg.default
end

log:info (string.format ("hrtf-routing: default=%s, sink=%s", cfg.default, cfg.sink))

SimpleEventHook {
  name = "linking/hrtf-route-spatial",
  before = "linking/find-defined-target",
  interests = {
    EventInterest {
      Constraint { "event.type", "=", "select-target" },
    },
  },
  execute = function (event)
    local _, om, si, si_props, _, target =
        lutils:unwrap_select_target_event (event)

    if target then return end                                   -- already decided
    if si_props ["media.class"] ~= "Stream/Output/Audio" then return end
    -- loop guard: our own playback stream / anything in the sink's link group
    if si_props ["node.name"] == cfg.sink .. ".output" then return end
    -- the user (pavucontrol, app, metadata) chose a target explicitly: respect it
    if si_props ["target.object"] ~= nil or si_props ["node.target"] ~= nil then return end
    local metadata = cutils.get_default_metadata_object ()
    if metadata and (metadata:find (si_props ["node.id"], "target.object") ~= nil or
                     metadata:find (si_props ["node.id"], "target.node") ~= nil) then
      return
    end

    -- which node properties did the rules see: the stream node's own (media.role, application.*)
    local node = si:get_associated_proxy ("node")
    local props = node and node.properties or si_props
    if profile_of (props) ~= "spatial" then return end

    for lnkbl in om:iterate { type = "SiLinkable" } do
      local tp = lnkbl.properties
      if tp ["node.name"] == cfg.sink and
         tp ["item.node.direction"] == cutils.getTargetDirection (si_props) then
        local group = tp ["node.link-group"]
        if group ~= nil and group == si_props ["node.link-group"] then return end
        if lutils.canLink (si_props, lnkbl) then
          log:info (si, string.format ("spatial: %s -> %s",
              tostring (si_props ["node.name"]), cfg.sink))
          event:set_data ("target", lnkbl)
        end
        return
      end
    end
    -- sink absent: fall through to the normal policy (default sink)
  end
}:register ()
