### Per class (target sources; mean over items)

gc = great-circle error of the template-matched direction (deg); lat = lateral-angle error; pol = polar-angle error (|lateral| <= 60 only); el = elevation error; FB = front/back flip rate; SD = log-spectral distance to the ideal render (dB, level-removed); |dITD| (us); ILD = RMS ILD error (dB); coh = linear coherence source->ears.

| class | system | n | gc | lat | pol | el | FB | SD | abs dITD | ILD | coh |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1_pan | upmix_on_room_off | 46 | 8.7 | 8.7 | 5.0 | 0.0 | 0.02 | 1.74 | 63 | 2.22 | 1.00 |
| 1_pan | upmix_on_room_light | 46 | 8.7 | 8.7 | 5.0 | 0.0 | 0.02 | 1.90 | 65 | 2.36 | 0.99 |
| 1_pan | upmix_on_room_medium | 46 | 9.2 | 9.2 | 5.0 | 0.0 | 0.02 | 2.17 | 72 | 2.64 | 0.96 |
| 2_proxy | upmix_on_room_off | 14 | 66.7 | 16.8 | 105.0 | 15.7 | 0.43 | 5.28 | 159 | 5.55 | 0.76 |
| 2_proxy | upmix_on_room_light | 14 | 67.5 | 17.0 | 106.4 | 16.4 | 0.36 | 5.25 | 158 | 5.60 | 0.76 |
| 2_proxy | upmix_on_room_medium | 14 | 65.8 | 15.7 | 101.6 | 15.0 | 0.36 | 5.31 | 157 | 5.72 | 0.74 |
| 3_binaural | upmix_on_room_off | 19 | 21.6 | 0.0 | 27.3 | 6.8 | 0.11 | 1.31 | 0 | 0.01 | 1.00 |
| 3_binaural | upmix_on_room_light | 19 | 21.6 | 0.0 | 27.3 | 6.8 | 0.11 | 1.33 | 0 | 0.27 | 1.00 |
| 3_binaural | upmix_on_room_medium | 19 | 17.4 | 0.0 | 22.0 | 7.9 | 0.05 | 1.36 | 1 | 0.43 | 0.99 |
| 4_matrix | upmix_on_room_off | 15 | 68.7 | 43.8 | 64.9 | 43.3 | 0.13 | 4.41 | 480 | 4.99 | 1.00 |
| 4_matrix | upmix_on_room_light | 15 | 69.0 | 43.7 | 66.5 | 44.0 | 0.13 | 4.40 | 479 | 4.92 | 1.00 |
| 4_matrix | upmix_on_room_medium | 15 | 71.2 | 44.1 | 72.2 | 45.3 | 0.13 | 4.42 | 478 | 4.92 | 0.99 |
| 5_mix | upmix_on_room_off | 12 | 32.2 | 14.7 | 35.7 | 15.8 | 0.25 | 4.44 | 165 | 6.44 | 0.34 |
| 5_mix | upmix_on_room_light | 12 | 27.9 | 15.6 | 25.0 | 15.0 | 0.17 | 4.42 | 163 | 6.40 | 0.34 |
| 5_mix | upmix_on_room_medium | 12 | 35.1 | 16.4 | 43.6 | 20.8 | 0.25 | 4.40 | 166 | 6.34 | 0.34 |
| 6_moving | upmix_on_room_off | 4 | 16.8 | 8.3 | 17.4 | 10.8 | 0.04 | 2.33 | 95 | 2.57 | 0.74 |
| 6_moving | upmix_on_room_light | 4 | 16.8 | 8.3 | 17.4 | 10.8 | 0.04 | 2.32 | 95 | 2.53 | 0.74 |
| 6_moving | upmix_on_room_medium | 4 | 19.0 | 8.5 | 21.4 | 10.9 | 0.05 | 2.41 | 98 | 2.66 | 0.73 |
| 7_v2 | upmix_on_room_off | 12 | 48.6 | 14.2 | 64.6 | 22.5 | 0.50 | 11.32 | 141 | 6.04 | 0.59 |
| 7_v2 | upmix_on_room_light | 12 | 43.8 | 16.7 | 59.2 | 23.3 | 0.50 | 11.60 | 162 | 6.12 | 0.59 |
| 7_v2 | upmix_on_room_medium | 12 | 42.0 | 14.3 | 64.2 | 24.2 | 0.50 | 11.94 | 141 | 6.21 | 0.59 |

### Ambience sources (decorrelated L/R beds in mixtures)

| system | mean IACC | mean abs ILD (dB) | mean abs ITD (us) |
|---|---|---|---|
| upmix_on_room_off | 0.46 | 7.2 | 566 |
| upmix_on_room_light | 0.44 | 6.6 | 563 |
| upmix_on_room_medium | 0.41 | 6.0 | 564 |

### Per item / source: intended -> estimated direction (az, el), gc error, SD

| item | src | intended | upmix_on_room_off | upmix_on_room_light | upmix_on_room_medium |
|---|---|---|---|---|---|
| pan_cp_lin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| pan_cp_lin_az+10 | s | (10,0) | (10,0) gc 0 SD 0.1 | (10,0) gc 0 SD 0.6 | (10,0) gc 0 SD 1.0 |
| pan_cp_lin_az+20 | s | (20,0) | (20,0) gc 0 SD 0.2 | (20,0) gc 0 SD 0.7 | (20,0) gc 0 SD 1.1 |
| pan_cp_lin_az+30 | s | (30,0) | (30,0) gc 0 SD 0.2 | (30,0) gc 0 SD 0.7 | (30,0) gc 0 SD 1.2 |
| pan_cp_lin_az+45 | s | (45,0) | (45,0) gc 0 SD 0.3 | (45,0) gc 0 SD 0.8 | (45,0) gc 0 SD 1.3 |
| pan_cp_lin_az+60 | s | (60,0) | (60,0) gc 0 SD 0.4 | (60,0) gc 0 SD 1.2 | (60,0) gc 0 SD 1.7 |
| pan_cp_lin_az+75 | s | (75,0) | (75,0) gc 0 SD 0.4 | (75,0) gc 0 SD 1.1 | (75,0) gc 0 SD 1.6 |
| pan_cp_lin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 | (90,0) gc 0 SD 0.7 | (90,0) gc 0 SD 1.1 |
| pan_cp_lin_az-30 | s | (-30,0) | (-30,0) gc 0 SD 0.2 | (-30,0) gc 0 SD 0.7 | (-30,0) gc 0 SD 1.0 |
| pan_cp_lin_az-60 | s | (-60,0) | (-60,0) gc 0 SD 0.4 | (-60,0) gc 0 SD 1.1 | (-60,0) gc 0 SD 1.7 |
| pan_cp_lin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 | (-90,0) gc 0 SD 0.8 | (-90,0) gc 0 SD 1.2 |
| pan_cp_sin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| pan_cp_sin_az+10 | s | (10,0) | (15,0) gc 5 SD 0.9 | (15,0) gc 5 SD 1.1 | (15,0) gc 5 SD 1.3 |
| pan_cp_sin_az+20 | s | (20,0) | (30,0) gc 10 SD 1.6 | (30,0) gc 10 SD 1.7 | (30,0) gc 10 SD 1.9 |
| pan_cp_sin_az+30 | s | (30,0) | (45,0) gc 15 SD 2.3 | (45,0) gc 15 SD 2.2 | (45,0) gc 15 SD 2.3 |
| pan_cp_sin_az+45 | s | (45,0) | (65,0) gc 20 SD 3.6 | (65,0) gc 20 SD 3.2 | (65,0) gc 20 SD 3.1 |
| pan_cp_sin_az+60 | s | (60,0) | (80,0) gc 20 SD 3.5 | (80,0) gc 20 SD 3.3 | (85,0) gc 25 SD 3.4 |
| pan_cp_sin_az+75 | s | (75,0) | (85,0) gc 10 SD 2.4 | (90,0) gc 15 SD 2.3 | (90,0) gc 15 SD 2.5 |
| pan_cp_sin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 | (90,0) gc 0 SD 0.7 | (90,0) gc 0 SD 1.1 |
| pan_cp_sin_az-30 | s | (-30,0) | (-45,0) gc 15 SD 2.3 | (-45,0) gc 15 SD 2.2 | (-45,0) gc 15 SD 2.2 |
| pan_cp_sin_az-60 | s | (-60,0) | (-80,0) gc 20 SD 3.5 | (-75,0) gc 15 SD 3.2 | (-80,0) gc 20 SD 3.3 |
| pan_cp_sin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 | (-90,0) gc 0 SD 0.8 | (-90,0) gc 0 SD 1.2 |
| pan_lin_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| pan_lin_az+10 | s | (10,0) | (15,0) gc 5 SD 1.2 | (15,0) gc 5 SD 1.4 | (15,0) gc 5 SD 1.8 |
| pan_lin_az+20 | s | (20,0) | (25,0) gc 5 SD 0.8 | (25,0) gc 5 SD 1.0 | (25,0) gc 5 SD 1.3 |
| pan_lin_az+30 | s | (30,0) | (35,0) gc 5 SD 1.9 | (35,0) gc 5 SD 2.0 | (40,0) gc 10 SD 2.3 |
| pan_lin_az+45 | s | (45,0) | (55,0) gc 10 SD 2.1 | (55,0) gc 10 SD 2.0 | (55,0) gc 10 SD 2.2 |
| pan_lin_az+60 | s | (60,0) | (70,0) gc 10 SD 3.0 | (75,0) gc 15 SD 2.5 | (75,0) gc 15 SD 2.8 |
| pan_lin_az+75 | s | (75,0) | (80,0) gc 5 SD 1.4 | (80,0) gc 5 SD 1.5 | (90,0) gc 15 SD 1.9 |
| pan_lin_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 | (90,0) gc 0 SD 0.7 | (90,0) gc 0 SD 1.1 |
| pan_lin_az-30 | s | (-30,0) | (-35,0) gc 5 SD 1.9 | (-35,0) gc 5 SD 2.0 | (-35,0) gc 5 SD 2.1 |
| pan_lin_az-60 | s | (-60,0) | (-70,0) gc 10 SD 3.0 | (-65,0) gc 5 SD 2.5 | (-65,0) gc 5 SD 2.6 |
| pan_lin_az-90 | s | (-90,0) | (-90,0) gc 0 SD 0.4 | (-90,0) gc 0 SD 0.8 | (-90,0) gc 0 SD 1.2 |
| pan_oal_basic_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| pan_oal_basic_az+30 | s | (30,0) | (45,0) gc 15 SD 2.8 | (45,0) gc 15 SD 2.7 | (45,0) gc 15 SD 2.8 |
| pan_oal_basic_az+60 | s | (60,0) | (75,0) gc 15 SD 3.2 | (75,0) gc 15 SD 3.1 | (75,0) gc 15 SD 3.3 |
| pan_oal_basic_az+90 | s | (90,0) | (90,0) gc 0 SD 0.4 | (90,0) gc 0 SD 0.7 | (90,0) gc 0 SD 1.1 |
| pan_oal_basic_az-45 | s | (-45,0) | (-65,0) gc 20 SD 3.5 | (-65,0) gc 20 SD 3.2 | (-60,0) gc 15 SD 3.0 |
| pan_pw51dm_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| pan_pw51dm_az+15 | s | (15,0) | (45,0) gc 30 SD 4.2 | (45,0) gc 30 SD 4.1 | (45,0) gc 30 SD 4.0 |
| pan_pw51dm_az+30 | s | (30,0) | (90,0) gc 60 SD 4.7 | (90,0) gc 60 SD 4.5 | (90,0) gc 60 SD 4.5 |
| pan_pw51dm_az+60 | s | (60,0) | (90,0) gc 30 SD 3.7 | (90,0) gc 30 SD 3.8 | (90,0) gc 30 SD 4.0 |
| pan_pw51dm_az-30 | s | (-30,0) | (-90,0) gc 60 FB! SD 4.7 | (-90,0) gc 60 FB! SD 4.5 | (-90,0) gc 60 FB! SD 4.6 |
| pan_dist_az+30 | s | (30,0) | (30,0) gc 0 SD 4.1 | (30,0) gc 0 SD 4.2 | (35,0) gc 5 SD 4.6 |
| pan_dist_az-60 | s | (-60,0) | (-60,0) gc 0 SD 5.4 | (-60,0) gc 0 SD 5.5 | (-60,0) gc 0 SD 5.9 |
| pan_dist_az+0 | s | (0,0) | (0,0) gc 0 SD 2.9 | (0,0) gc 0 SD 3.0 | (0,0) gc 0 SD 3.3 |
| proxy_az+180_el+0 | s | (-180,0) | (102,30) gc 80 SD 5.4 | (102,30) gc 80 SD 5.5 | (102,30) gc 80 SD 5.5 |
| proxy_az+150_el+0 | s | (150,0) | (145,10) gc 11 SD 5.8 | (140,20) gc 22 SD 5.9 | (140,20) gc 22 SD 6.1 |
| proxy_az+120_el+0 | s | (120,0) | (102,30) gc 35 SD 8.2 | (102,30) gc 35 SD 8.3 | (102,30) gc 35 SD 8.4 |
| proxy_az-135_el+0 | s | (-135,0) | (-102,30) gc 43 SD 7.0 | (-102,30) gc 43 SD 7.1 | (-102,30) gc 43 SD 7.3 |
| proxy_az-150_el+0 | s | (-150,0) | (-102,30) gc 55 SD 5.8 | (-102,30) gc 55 SD 5.9 | (-122,40) gc 47 SD 6.1 |
| proxy_az+0_el+50 | s | (0,50) | (0,0) gc 50 SD 6.9 | (0,0) gc 50 SD 6.9 | (0,0) gc 50 SD 7.0 |
| proxy_az+60_el+40 | s | (58,40) | (60,0) gc 40 SD 5.2 | (60,0) gc 40 SD 5.1 | (84,30) gc 24 SD 5.1 |
| proxy_oal_basic_az+180 | s | (-180,0) | (0,0) gc 180 FB! SD 3.2 | (0,0) gc 180 FB! SD 3.3 | (0,0) gc 180 FB! SD 3.2 |
| proxy_oal_basic_az+150 | s | (150,0) | (65,0) gc 85 FB! SD 6.4 | (60,0) gc 90 FB! SD 5.7 | (60,0) gc 90 FB! SD 5.5 |
| proxy_oal_basic_az-120 | s | (-120,0) | (-85,0) gc 35 FB! SD 4.3 | (-90,0) gc 30 SD 4.0 | (-90,0) gc 30 SD 4.1 |
| proxy_pw51dm_az+110 | s | (110,0) | (90,0) gc 20 FB! SD 3.8 | (90,0) gc 20 FB! SD 4.0 | (90,0) gc 20 FB! SD 4.1 |
| proxy_pw51dm_az-110 | s | (-110,0) | (-90,0) gc 20 SD 3.8 | (-90,0) gc 20 SD 4.0 | (-90,0) gc 20 SD 4.1 |
| proxy_pw51dm_az+145 | s | (145,0) | (45,0) gc 100 FB! SD 4.8 | (45,0) gc 100 FB! SD 4.6 | (45,0) gc 100 FB! SD 4.6 |
| proxy_pw51dm_az+180 | s | (-180,0) | (0,0) gc 180 FB! SD 3.2 | (0,0) gc 180 FB! SD 3.3 | (0,0) gc 180 FB! SD 3.2 |
| bin_az+0_el+0 | s | (0,0) | (0,0) gc 0 SD 3.9 | (0,0) gc 0 SD 3.9 | (0,0) gc 0 SD 4.0 |
| bin_az+30_el+0 | s | (30,0) | (30,0) gc 0 SD 0.0 | (30,0) gc 0 SD 0.0 | (30,0) gc 0 SD 0.0 |
| bin_az+60_el+0 | s | (60,0) | (60,0) gc 0 SD 0.0 | (60,0) gc 0 SD 0.0 | (60,0) gc 0 SD 0.0 |
| bin_az+90_el+0 | s | (90,0) | (90,0) gc 0 SD 0.0 | (90,0) gc 0 SD 0.0 | (90,0) gc 0 SD 0.0 |
| bin_az+120_el+0 | s | (120,0) | (120,0) gc 0 SD 0.0 | (120,0) gc 0 SD 0.0 | (120,0) gc 0 SD 0.0 |
| bin_az+150_el+0 | s | (150,0) | (150,0) gc 0 SD 0.0 | (150,0) gc 0 SD 0.0 | (150,0) gc 0 SD 0.0 |
| bin_az+180_el+0 | s | (-180,0) | (0,0) gc 180 FB! SD 4.1 | (0,0) gc 180 FB! SD 4.2 | (0,0) gc 180 FB! SD 4.3 |
| bin_az-30_el+0 | s | (-30,0) | (-30,0) gc 0 SD 0.0 | (-30,0) gc 0 SD 0.0 | (-30,0) gc 0 SD 0.0 |
| bin_az-90_el+0 | s | (-90,0) | (-90,0) gc 0 SD 0.0 | (-90,0) gc 0 SD 0.0 | (-90,0) gc 0 SD 0.0 |
| bin_az-150_el+0 | s | (-150,0) | (-150,0) gc 0 SD 0.0 | (-150,0) gc 0 SD 0.0 | (-150,0) gc 0 SD 0.0 |
| bin_az+0_el+40 | s | (0,40) | (0,30) gc 10 SD 4.1 | (0,30) gc 10 SD 4.2 | (0,30) gc 10 SD 4.3 |
| bin_az+30_el+40 | s | (32,40) | (32,40) gc 0 SD 0.0 | (32,40) gc 0 SD 0.0 | (32,40) gc 0 SD 0.0 |
| bin_az+150_el+40 | s | (148,40) | (148,40) gc 0 SD 0.0 | (148,40) gc 0 SD 0.0 | (148,40) gc 0 SD 0.0 |
| bin_az+180_el+40 | s | (-180,40) | (0,10) gc 130 FB! SD 4.2 | (0,10) gc 130 FB! SD 4.2 | (-180,-10) gc 50 SD 4.3 |
| bin_az+0_el-30 | s | (0,-30) | (0,-30) gc 0 SD 4.3 | (0,-30) gc 0 SD 4.4 | (0,-30) gc 0 SD 4.5 |
| bin_az+45_el-30 | s | (42,-30) | (42,-30) gc 0 SD 0.0 | (42,-30) gc 0 SD 0.0 | (42,-30) gc 0 SD 0.0 |
| bin_az+0_el+90 | s | (0,90) | (0,0) gc 90 SD 4.2 | (0,0) gc 90 SD 4.3 | (0,0) gc 90 SD 4.4 |
| bin_az+90_el+30 | s | (90,30) | (90,30) gc 0 SD 0.0 | (90,30) gc 0 SD 0.0 | (90,30) gc 0 SD 0.0 |
| bin_az-120_el+20 | s | (-120,20) | (-120,20) gc 0 SD 0.0 | (-120,20) gc 0 SD 0.0 | (-120,20) gc 0 SD 0.0 |
| uhj_az+0 | s | (0,0) | (150,80) gc 99 FB! SD 4.1 | (150,80) gc 99 FB! SD 4.1 | (150,80) gc 99 FB! SD 4.1 |
| uhj_az+45 | s | (45,0) | (55,0) gc 10 SD 2.9 | (55,10) gc 14 SD 2.7 | (84,30) gc 48 SD 2.6 |
| uhj_az+90 | s | (90,0) | (-120,80) gc 99 SD 5.0 | (-120,80) gc 99 SD 5.0 | (-120,80) gc 99 SD 5.0 |
| uhj_az+135 | s | (135,0) | (-90,80) gc 97 SD 4.5 | (-90,80) gc 97 SD 4.5 | (-90,80) gc 97 SD 4.5 |
| uhj_az+180 | s | (-180,0) | (-130,60) gc 71 SD 3.3 | (-130,60) gc 71 SD 3.3 | (-130,60) gc 71 SD 3.3 |
| uhj_az-90 | s | (-90,0) | (-45,-40) gc 57 SD 5.0 | (-45,-40) gc 57 SD 5.0 | (-45,-40) gc 57 SD 5.0 |
| uhj_az-135 | s | (-135,0) | (-120,60) gc 61 SD 4.5 | (-120,60) gc 61 SD 4.5 | (-120,60) gc 61 SD 4.5 |
| dpl2_az+30 | s | (30,0) | (90,0) gc 60 SD 4.7 | (90,0) gc 60 SD 4.5 | (90,0) gc 60 SD 4.5 |
| dpl2_az+0 | s | (0,0) | (0,0) gc 0 SD 0.1 | (0,0) gc 0 SD 0.6 | (0,0) gc 0 SD 0.9 |
| dpl2_az-30 | s | (-30,0) | (-90,0) gc 60 FB! SD 4.7 | (-90,0) gc 60 FB! SD 4.5 | (-90,0) gc 60 FB! SD 4.6 |
| dpl2_az+110 | s | (110,0) | (-128,50) gc 110 SD 7.5 | (-128,50) gc 110 SD 7.5 | (-128,50) gc 110 SD 7.5 |
| dpl2_az-110 | s | (-110,0) | (128,50) gc 110 SD 7.5 | (128,50) gc 110 SD 7.5 | (128,50) gc 110 SD 7.5 |
| dpl2_az+180 | s | (-180,0) | (-120,50) gc 71 SD 3.3 | (120,50) gc 71 SD 3.3 | (120,50) gc 71 SD 3.3 |
| dpl2_az+145 | s | (145,0) | (120,50) gc 54 SD 4.5 | (120,50) gc 54 SD 4.5 | (120,50) gc 54 SD 4.5 |
| dpl1_surround | s | (-180,0) | (120,50) gc 71 SD 4.5 | (-120,50) gc 71 SD 4.5 | (-120,50) gc 71 SD 4.5 |
| mix_pan45_bin150_amb | pan | (45,0) | (50,0) gc 5 SD 2.4 | (50,0) gc 5 SD 2.3 | (84,30) gc 48 SD 2.4 |
| mix_pan45_bin150_amb | bin | (150,0) | (135,20) gc 25 SD 3.8 | (135,20) gc 25 SD 3.8 | (135,20) gc 25 SD 3.8 |
| mix_pan-30_pan60_amb | panA | (-30,0) | (0,10) gc 31 SD 6.1 | (0,10) gc 31 SD 6.0 | (0,10) gc 31 SD 5.7 |
| mix_pan-30_pan60_amb | panB | (60,0) | (30,10) gc 31 SD 5.2 | (30,10) gc 31 SD 5.3 | (128,50) gc 76 FB! SD 5.4 |
| mix_bin120_bin-60_amb | binA | (120,0) | (85,10) gc 36 FB! SD 4.6 | (85,10) gc 36 FB! SD 4.6 | (85,10) gc 36 FB! SD 4.9 |
| mix_bin120_bin-60_amb | binB | (-60,0) | (-65,0) gc 5 SD 4.5 | (-85,0) gc 25 SD 4.5 | (-85,0) gc 25 SD 4.4 |
| mix_uhj180_pan30_amb | uhj | (-180,0) | (-120,50) gc 71 SD 4.2 | (-120,50) gc 71 SD 4.2 | (-120,50) gc 71 SD 4.1 |
| mix_uhj180_pan30_amb | pan | (30,0) | (132,-30) gc 100 FB! SD 4.0 | (40,10) gc 14 SD 3.6 | (40,10) gc 14 SD 3.3 |
| mix_bursts_bin160_over_pan0 | bursts | (160,0) | (150,10) gc 14 SD 3.1 | (150,10) gc 14 SD 3.2 | (150,10) gc 14 SD 3.3 |
| mix_bursts_bin160_over_pan0 | steady | (0,0) | (0,0) gc 0 SD 2.1 | (0,0) gc 0 SD 2.2 | (0,0) gc 0 SD 2.5 |
| mix_pan-60_dpl2rear_amb | pan | (-60,0) | (-90,20) gc 36 FB! SD 6.1 | (-102,30) gc 50 FB! SD 6.1 | (-102,30) gc 50 FB! SD 5.9 |
| mix_pan-60_dpl2rear_amb | dpl2 | (110,0) | (102,30) gc 31 SD 7.2 | (102,30) gc 31 SD 7.2 | (102,30) gc 31 SD 7.2 |
| move_pan_sweep | s | moving | gc 1 (max 4) FB 0.00 SD 1.4 | gc 2 (max 8) FB 0.00 SD 1.5 | gc 2 (max 8) FB 0.00 SD 1.9 |
| move_bin_circle | s | moving | gc 2 (max 6) FB 0.00 SD 2.4 | gc 2 (max 6) FB 0.00 SD 2.4 | gc 9 (max 141) FB 0.05 SD 2.4 |
| move_bin_front_back_left | s | moving | gc 1 (max 3) FB 0.00 SD 0.9 | gc 1 (max 3) FB 0.00 SD 0.9 | gc 1 (max 3) FB 0.00 SD 0.9 |
| move_uhj_circle | s | moving | gc 63 (max 129) FB 0.15 SD 4.6 | gc 63 (max 129) FB 0.15 SD 4.6 | gc 64 (max 149) FB 0.15 SD 4.5 |
| v2_binburst_after_silence | s | (-120,0) | (-120,0) gc 0 SD 0.0 | (-120,0) gc 0 SD 0.0 | (-120,0) gc 0 SD 0.0 |
| v2_binburst_after_pan | pan | (30,0) | (30,0) gc 0 SD 0.2 | (30,0) gc 0 SD 0.7 | (30,0) gc 0 SD 1.2 |
| v2_binburst_after_pan | bin | (-120,0) | (-120,0) gc 0 SD 0.9 | (-120,0) gc 0 SD 0.8 | (-120,0) gc 0 SD 0.8 |
| v2_bin60_rev_drr+10 | s | (60,0) | (60,0) gc 0 SD 1.8 | (60,0) gc 0 SD 1.8 | (60,0) gc 0 SD 1.8 |
| v2_bin60_rev_drr+5 | s | (60,0) | (96,30) gc 46 FB! SD 3.0 | (96,30) gc 46 FB! SD 3.0 | (96,30) gc 46 FB! SD 3.0 |
| v2_bin60_rev_drr+0 | s | (60,0) | (108,30) gc 55 FB! SD 4.5 | (108,30) gc 55 FB! SD 4.5 | (108,30) gc 55 FB! SD 4.5 |
| v2_bin60_rev_drr-5 | s | (60,0) | (102,30) gc 50 FB! SD 6.3 | (102,30) gc 50 FB! SD 6.4 | (102,30) gc 50 FB! SD 6.3 |
| v2_bin60_rev_drr-10 | s | (60,0) | (102,30) gc 50 FB! SD 7.4 | (102,30) gc 50 FB! SD 7.4 | (102,30) gc 50 FB! SD 7.4 |
| v2_binlo_panhi | bin | (135,0) | (110,60) gc 63 SD 32.0 | (110,60) gc 63 SD 31.9 | (110,60) gc 63 SD 31.7 |
| v2_binlo_panhi | pan | (-30,0) | (150,10) gc 170 FB! SD 23.7 | (95,20) gc 123 FB! SD 23.8 | (95,10) gc 124 FB! SD 24.3 |
| v2_panlo_binhi | bin | (135,0) | (-160,0) gc 65 SD 23.7 | (-170,0) gc 55 SD 26.5 | (110,20) gc 32 SD 30.0 |
| v2_panlo_binhi | pan | (-30,0) | (-90,80) gc 85 FB! SD 32.3 | (-90,80) gc 85 FB! SD 32.2 | (-90,80) gc 85 FB! SD 32.1 |
