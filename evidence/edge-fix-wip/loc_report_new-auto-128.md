### Per class (target sources; mean over items)

gc = great-circle error of the template-matched direction (deg); lat = lateral-angle error; pol = polar-angle error (|lateral| <= 60 only); el = elevation error; FB = front/back flip rate; SD = log-spectral distance to the ideal render (dB, level-removed); |dITD| (us); ILD = RMS ILD error (dB); coh = linear coherence source->ears.

| class | system | n | gc | lat | pol | el | FB | SD | abs dITD | ILD | coh |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1_pan | upmix_on | 46 | 8.7 | 8.7 | 5.0 | 0.0 | 0.02 | 1.74 | 63 | 2.22 | 1.00 |
| 2_proxy | upmix_on | 14 | 65.2 | 15.5 | 101.9 | 15.7 | 0.43 | 5.35 | 147 | 5.61 | 0.75 |
| 3_binaural | upmix_on | 19 | 21.6 | 0.0 | 27.3 | 6.8 | 0.11 | 1.31 | 0 | 0.01 | 1.00 |
| 4_matrix | upmix_on | 15 | 66.4 | 43.4 | 64.5 | 42.7 | 0.13 | 4.41 | 456 | 4.99 | 1.00 |
| 5_mix | upmix_on | 12 | 42.2 | 15.7 | 63.6 | 20.0 | 0.42 | 4.56 | 175 | 6.83 | 0.33 |
| 6_moving | upmix_on | 4 | 17.2 | 8.3 | 18.6 | 10.6 | 0.04 | 2.43 | 94 | 2.65 | 0.74 |
| 7_v2 | upmix_on | 12 | 45.0 | 17.2 | 59.7 | 25.0 | 0.42 | 10.63 | 167 | 6.61 | 0.59 |

### Ambience sources (decorrelated L/R beds in mixtures)

| system | mean IACC | mean abs ILD (dB) | mean abs ITD (us) |
|---|---|---|---|
| upmix_on | 0.44 | 6.7 | 564 |

### Per item / source: intended -> estimated direction (az, el), gc error, SD

| item | src | intended | upmix_on |
|---|---|---|---|
| pan_cp_lin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| pan_cp_lin_az+10 | s | (10,0) | (10,0) gc 0 SD 0.1 |
| pan_cp_lin_az+20 | s | (20,0) | (20,0) gc 0 SD 0.2 |
| pan_cp_lin_az+30 | s | (30,0) | (30,0) gc 0 SD 0.2 |
| pan_cp_lin_az+45 | s | (45,0) | (45,0) gc 0 SD 0.3 |
| pan_cp_lin_az+60 | s | (60,0) | (60,0) gc 0 SD 0.4 |
| pan_cp_lin_az+75 | s | (75,0) | (75,0) gc 0 SD 0.4 |
| pan_cp_lin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 |
| pan_cp_lin_az-30 | s | (-30,0) | (-30,0) gc 0 SD 0.2 |
| pan_cp_lin_az-60 | s | (-60,0) | (-60,0) gc 0 SD 0.4 |
| pan_cp_lin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 |
| pan_cp_sin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| pan_cp_sin_az+10 | s | (10,0) | (15,0) gc 5 SD 0.9 |
| pan_cp_sin_az+20 | s | (20,0) | (30,0) gc 10 SD 1.6 |
| pan_cp_sin_az+30 | s | (30,0) | (45,0) gc 15 SD 2.3 |
| pan_cp_sin_az+45 | s | (45,0) | (65,0) gc 20 SD 3.6 |
| pan_cp_sin_az+60 | s | (60,0) | (80,0) gc 20 SD 3.5 |
| pan_cp_sin_az+75 | s | (75,0) | (85,0) gc 10 SD 2.4 |
| pan_cp_sin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 |
| pan_cp_sin_az-30 | s | (-30,0) | (-45,0) gc 15 SD 2.3 |
| pan_cp_sin_az-60 | s | (-60,0) | (-80,0) gc 20 SD 3.5 |
| pan_cp_sin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 |
| pan_lin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| pan_lin_az+10 | s | (10,0) | (15,0) gc 5 SD 1.2 |
| pan_lin_az+20 | s | (20,0) | (25,0) gc 5 SD 0.8 |
| pan_lin_az+30 | s | (30,0) | (35,0) gc 5 SD 1.9 |
| pan_lin_az+45 | s | (45,0) | (55,0) gc 10 SD 2.1 |
| pan_lin_az+60 | s | (60,0) | (70,0) gc 10 SD 3.0 |
| pan_lin_az+75 | s | (75,0) | (80,0) gc 5 SD 1.4 |
| pan_lin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 |
| pan_lin_az-30 | s | (-30,0) | (-35,0) gc 5 SD 1.9 |
| pan_lin_az-60 | s | (-60,0) | (-70,0) gc 10 SD 3.0 |
| pan_lin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 |
| pan_oal_basic_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| pan_oal_basic_az+30 | s | (30,0) | (45,0) gc 15 SD 2.8 |
| pan_oal_basic_az+60 | s | (60,0) | (75,0) gc 15 SD 3.2 |
| pan_oal_basic_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 |
| pan_oal_basic_az-45 | s | (-45,0) | (-65,0) gc 20 SD 3.5 |
| pan_pw51dm_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| pan_pw51dm_az+15 | s | (15,0) | (45,0) gc 30 SD 4.2 |
| pan_pw51dm_az+30 | s | (30,0) | (90,0) gc 60 SD 4.7 |
| pan_pw51dm_az+60 | s | (60,0) | (90,0) gc 30 SD 3.7 |
| pan_pw51dm_az-30 | s | (-30,0) | (-90,0) gc 60 FB! SD 4.7 |
| pan_dist_az+30 | s | (30,0) | (30,0) gc 0 SD 4.1 |
| pan_dist_az-60 | s | (-60,0) | (-60,0) gc 0 SD 5.4 |
| pan_dist_az+0 | s | (0,0) | (0,0) gc 0 SD 2.9 |
| proxy_az+180_el+0 | s | (-180,0) | (-102,30) gc 80 SD 5.3 |
| proxy_az+150_el+0 | s | (150,0) | (140,20) gc 22 SD 5.8 |
| proxy_az+120_el+0 | s | (120,0) | (102,30) gc 35 SD 9.7 |
| proxy_az-135_el+0 | s | (-135,0) | (-102,30) gc 43 SD 6.9 |
| proxy_az-150_el+0 | s | (-150,0) | (-140,20) gc 22 SD 5.8 |
| proxy_az+0_el+50 | s | (0,50) | (0,0) gc 50 SD 6.8 |
| proxy_az+60_el+40 | s | (58,40) | (60,0) gc 40 SD 5.2 |
| proxy_oal_basic_az+180 | s | (-180,0) | (0,0) gc 180 FB! SD 3.2 |
| proxy_oal_basic_az+150 | s | (150,0) | (65,0) gc 85 FB! SD 6.4 |
| proxy_oal_basic_az-120 | s | (-120,0) | (-85,0) gc 35 FB! SD 4.3 |
| proxy_pw51dm_az+110 | s | (110,0) | (90,0) gc 20 FB! SD 3.8 |
| proxy_pw51dm_az-110 | s | (-110,0) | (-90,0) gc 20 SD 3.8 |
| proxy_pw51dm_az+145 | s | (145,0) | (45,0) gc 100 FB! SD 4.8 |
| proxy_pw51dm_az+180 | s | (-180,0) | (0,0) gc 180 FB! SD 3.2 |
| bin_az+0_el+0 | s | (0,0) | (0,0) gc 0 SD 3.9 |
| bin_az+30_el+0 | s | (30,0) | (30,0) gc 0 SD 0.0 |
| bin_az+60_el+0 | s | (60,0) | (60,0) gc 0 SD 0.0 |
| bin_az+90_el+0 | s | (90,0) | (90,0) gc 0 SD 0.0 |
| bin_az+120_el+0 | s | (120,0) | (120,0) gc 0 SD 0.0 |
| bin_az+150_el+0 | s | (150,0) | (150,0) gc 0 SD 0.0 |
| bin_az+180_el+0 | s | (-180,0) | (0,0) gc 180 FB! SD 4.1 |
| bin_az-30_el+0 | s | (-30,0) | (-30,0) gc 0 SD 0.0 |
| bin_az-90_el+0 | s | (-90,0) | (-90,0) gc 0 SD 0.0 |
| bin_az-150_el+0 | s | (-150,0) | (-150,0) gc 0 SD 0.0 |
| bin_az+0_el+40 | s | (0,40) | (0,30) gc 10 SD 4.1 |
| bin_az+30_el+40 | s | (32,40) | (32,40) gc 0 SD 0.0 |
| bin_az+150_el+40 | s | (148,40) | (148,40) gc 0 SD 0.0 |
| bin_az+180_el+40 | s | (-180,40) | (0,10) gc 130 FB! SD 4.2 |
| bin_az+0_el-30 | s | (0,-30) | (0,-30) gc 0 SD 4.3 |
| bin_az+45_el-30 | s | (42,-30) | (42,-30) gc 0 SD 0.0 |
| bin_az+0_el+90 | s | (0,90) | (0,0) gc 90 SD 4.2 |
| bin_az+90_el+30 | s | (90,30) | (90,30) gc 0 SD 0.0 |
| bin_az-120_el+20 | s | (-120,20) | (-120,20) gc 0 SD 0.0 |
| uhj_az+0 | s | (0,0) | (150,80) gc 99 FB! SD 4.1 |
| uhj_az+45 | s | (45,0) | (55,0) gc 10 SD 2.9 |
| uhj_az+90 | s | (90,0) | (-120,80) gc 99 SD 5.0 |
| uhj_az+135 | s | (135,0) | (-90,80) gc 97 SD 4.5 |
| uhj_az+180 | s | (-180,0) | (-130,60) gc 71 SD 3.3 |
| uhj_az-90 | s | (-90,0) | (-45,-40) gc 57 SD 5.0 |
| uhj_az-135 | s | (-135,0) | (-120,60) gc 61 SD 4.5 |
| dpl2_az+30 | s | (30,0) | (90,0) gc 60 SD 4.7 |
| dpl2_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 |
| dpl2_az-30 | s | (-30,0) | (-90,0) gc 60 FB! SD 4.7 |
| dpl2_az+110 | s | (110,0) | (-128,50) gc 110 SD 7.5 |
| dpl2_az-110 | s | (-110,0) | (-122,40) gc 42 SD 7.5 |
| dpl2_az+180 | s | (-180,0) | (120,50) gc 71 SD 3.3 |
| dpl2_az+145 | s | (145,0) | (-128,50) gc 88 SD 4.5 |
| dpl1_surround | s | (-180,0) | (120,50) gc 71 SD 4.5 |
| mix_pan45_bin150_amb | pan | (45,0) | (110,20) gc 67 FB! SD 2.9 |
| mix_pan45_bin150_amb | bin | (150,0) | (135,20) gc 25 SD 4.1 |
| mix_pan-30_pan60_amb | panA | (-30,0) | (0,10) gc 31 SD 5.9 |
| mix_pan-30_pan60_amb | panB | (60,0) | (30,10) gc 31 SD 5.2 |
| mix_bin120_bin-60_amb | binA | (120,0) | (85,10) gc 36 FB! SD 4.9 |
| mix_bin120_bin-60_amb | binB | (-60,0) | (-110,20) gc 53 FB! SD 5.0 |
| mix_uhj180_pan30_amb | uhj | (-180,0) | (-120,50) gc 71 SD 4.2 |
| mix_uhj180_pan30_amb | pan | (30,0) | (132,-30) gc 100 FB! SD 4.0 |
| mix_bursts_bin160_over_pan0 | bursts | (160,0) | (145,20) gc 25 SD 3.2 |
| mix_bursts_bin160_over_pan0 | steady | (0,0) | (0,0) gc 0 SD 1.9 |
| mix_pan-60_dpl2rear_amb | pan | (-60,0) | (-90,20) gc 36 FB! SD 6.1 |
| mix_pan-60_dpl2rear_amb | dpl2 | (110,0) | (102,30) gc 31 SD 7.2 |
| move_pan_sweep | s | moving | gc 2 (max 4) FB 0.00 SD 1.4 |
| move_bin_circle | s | moving | gc 2 (max 12) FB 0.00 SD 2.6 |
| move_bin_front_back_left | s | moving | gc 1 (max 3) FB 0.00 SD 1.1 |
| move_uhj_circle | s | moving | gc 64 (max 149) FB 0.15 SD 4.6 |
| v2_binburst_after_silence | s | (-120,0) | (-120,0) gc 0 SD 0.0 |
| v2_binburst_after_pan | pan | (30,0) | (30,0) gc 0 SD 0.3 |
| v2_binburst_after_pan | bin | (-120,0) | (-120,0) gc 0 SD 1.1 |
| v2_bin60_rev_drr+10 | s | (60,0) | (60,0) gc 0 SD 1.8 |
| v2_bin60_rev_drr+5 | s | (60,0) | (103,40) gc 56 FB! SD 3.4 |
| v2_bin60_rev_drr+0 | s | (60,0) | (108,30) gc 55 FB! SD 4.5 |
| v2_bin60_rev_drr-5 | s | (60,0) | (102,30) gc 50 FB! SD 6.4 |
| v2_bin60_rev_drr-10 | s | (60,0) | (102,30) gc 50 FB! SD 7.3 |
| v2_binlo_panhi | bin | (135,0) | (110,60) gc 63 SD 29.9 |
| v2_binlo_panhi | pan | (-30,0) | (102,30) gc 125 FB! SD 20.2 |
| v2_panlo_binhi | bin | (135,0) | (-165,0) gc 60 SD 22.5 |
| v2_panlo_binhi | pan | (-30,0) | (-60,80) gc 81 SD 30.1 |
