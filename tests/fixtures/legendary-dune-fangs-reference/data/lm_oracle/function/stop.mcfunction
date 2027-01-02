execute if data storage lm_oracle:fangs trace{status:"recording"} run data modify storage lm_oracle:fangs trace.status set value "finished"
execute if data storage lm_oracle:fangs trace{status:"finished"} store result storage lm_oracle:fangs trace.elapsed_ticks int 1 run scoreboard players get #elapsed lm_fangs
